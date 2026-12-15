package com.opencloudgaming.opennow

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequest
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val REPLY_CHANNEL = "opennow_bug_report_replies"
private const val REPLY_NOTIFICATION = 4213
private const val REPLY_WORK = "opennow-bug-report-replies"
private const val INBOX_CHECKED = "inbox_checked"
private const val OPEN_REPLY = "com.opencloudgaming.opennow.OPEN_BUG_REPORT"
private const val REPLY_LOG = "BugReportReplies"

internal fun bugReportReplyIntent(context: Context, reportId: String) =
    Intent(context, MainActivity::class.java).apply {
        action = OPEN_REPLY
        // Keep pending intents distinct without entering the opennow:// game launch route.
        data = Uri.Builder().scheme("opennow-internal").authority("bug-report").appendPath(reportId).build()
        flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
    }

internal fun Intent.bugReportReplyId(): String? =
    data?.lastPathSegment?.takeIf {
        action == OPEN_REPLY && data?.scheme == "opennow-internal" && data?.host == "bug-report" &&
            flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0 && it.length in 1..160
    }

internal data class BugReportReplyUpdate(
    val seen: Set<String>,
    val latest: AndroidBugReportComment?,
)

// A missing entry is an existing conversation's first sync. A newly submitted report starts
// with an explicit empty set so even a reply sent before the first fetch is delivered.
internal fun AndroidBugReportThread.replyUpdate(seen: Set<String>?): BugReportReplyUpdate {
    val replies = comments.filter {
        it.authorRole == "admin" && it.kind == "comment" && (it.body.isNotBlank() || it.files.isNotEmpty())
    }
    return BugReportReplyUpdate(
        seen = seen.orEmpty() + replies.map { it.id },
        latest = if (seen == null) null else replies.lastOrNull { it.id !in seen },
    )
}

internal class BugReportReplyNotifications(private val context: OpenNowApplication) {
    private val preferences by lazy { context.getSharedPreferences(REPLY_WORK, Context.MODE_PRIVATE) }
    private val manager by lazy { context.getSystemService(NotificationManager::class.java) }

    fun enabled(): Boolean {
        if (Build.VERSION.SDK_INT >= 33 &&
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) return false
        return manager.areNotificationsEnabled() && (Build.VERSION.SDK_INT < 26 ||
            manager.getNotificationChannel(REPLY_CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE)
    }

    suspend fun checkForReplies(discoverExisting: Boolean = false) {
        try {
            // Earlier versions kept no report list. Do one silent discovery on upgrade
            // without generating a device ID or polling installations with no reports.
            if (discoverExisting && preferences.contains(INBOX_CHECKED)) return
            val id = context.authStore.existingDeviceId()
            if (id == null) {
                preferences.edit().putBoolean(INBOX_CHECKED, true).apply()
                return
            }
            if (!enabled()) return
            val reports = fetchAndroidBugReportThreads(context.httpClient, androidBugReportReporterId(id))
            sync(reports, background = !discoverExisting)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            // Keep the last successful snapshot intact until the next check.
            Log.w(REPLY_LOG, "Could not check for replies: ${error.javaClass.simpleName}")
        }
    }

    suspend fun submitted(id: String) = update {
        if (!preferences.contains(id)) preferences.edit().putStringSet(id, emptySet()).apply()
        schedule()
    }

    suspend fun removed(id: String) = update {
        preferences.edit().remove(id).apply()
        manager.cancel(id, REPLY_NOTIFICATION)
        if (preferences.all.keys.all { it == INBOX_CHECKED }) {
            WorkManager.getInstance(context).cancelUniqueWork(REPLY_WORK)
        }
    }

    suspend fun sync(reports: List<AndroidBugReportThread>, background: Boolean = false) = update {
        val canNotify = enabled()
        for (report in reports) {
            val seen = preferences.getStringSet(report.id, null)
            // A worker may have started its request before the user deleted a report.
            if (background && seen == null) continue
            val result = report.replyUpdate(seen)
            if (result.seen == seen) continue
            if (canNotify && result.latest != null) post(report, result.latest)
            preferences.edit().putStringSet(report.id, result.seen).apply()
        }
        if (!background) {
            if (reports.isNotEmpty()) schedule()
            if (!preferences.contains(INBOX_CHECKED)) preferences.edit().putBoolean(INBOX_CHECKED, true).apply()
        }
    }

    // The inbox and WorkManager can finish in either order. Serialize the check, post and
    // write, without holding a lock over network I/O or failing a successful submission.
    private suspend fun update(block: () -> Unit) = withContext(Dispatchers.IO) {
        try {
            synchronized(this@BugReportReplyNotifications) { block() }
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Log.w(REPLY_LOG, "Could not update reply notifications", error)
        }
    }

    private fun schedule() {
        val request = PeriodicWorkRequest.Builder(BugReportReplyWorker::class.java, 15, TimeUnit.MINUTES)
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .setInitialDelay(15, TimeUnit.MINUTES)
            .build()
        WorkManager.getInstance(context).enqueueUniquePeriodicWork(REPLY_WORK, ExistingPeriodicWorkPolicy.KEEP, request)
    }

    private fun post(report: AndroidBugReportThread, reply: AndroidBugReportComment) {
        val localized = localizedAndroidContext(context)
        if (Build.VERSION.SDK_INT >= 26) {
            manager.createNotificationChannel(NotificationChannel(
                REPLY_CHANNEL, localized.getString(R.string.bug_report_reply_channel), NotificationManager.IMPORTANCE_DEFAULT,
            ))
        }
        val pending = PendingIntent.getActivity(
            context, 0, bugReportReplyIntent(context, report.id),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val text = reply.body.ifBlank { localized.getString(R.string.bug_report_inbox_attachments) }
        val notification = NotificationCompat.Builder(context, REPLY_CHANNEL)
            .setSmallIcon(R.drawable.ic_tab_stream)
            .setContentTitle(localized.getString(R.string.bug_report_reply_title, report.title))
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .setCategory(Notification.CATEGORY_MESSAGE)
            .setContentIntent(pending)
            .setAutoCancel(true)
            .build()
        manager.notify(report.id, REPLY_NOTIFICATION, notification)
    }
}

internal class BugReportReplyWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val app = applicationContext as OpenNowApplication
        app.bugReportReplies.checkForReplies()
        return Result.success()
    }
}
