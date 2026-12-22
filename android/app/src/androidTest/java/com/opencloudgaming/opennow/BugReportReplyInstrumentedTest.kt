package com.opencloudgaming.opennow

import android.app.Notification
import android.app.NotificationManager
import android.content.Intent
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.test.platform.app.InstrumentationRegistry
import java.util.UUID
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test

class BugReportReplyInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()
    private val context = InstrumentationRegistry.getInstrumentation().targetContext.applicationContext as OpenNowApplication
    private val id = UUID.randomUUID().toString()
    private val status = AndroidBugReportComment("s", "admin", "status", "Marked as completed", 20)
    private val reply = AndroidBugReportComment("r", "admin", "comment", "Please try again", 10)
    private val report = parseAndroidBugReportThreadResponse(
        """{"data":{"id":"$id","title":"Video freezes","status":"completed"}}""",
    )!!

    @Test fun tappingAReplyTargetsOneReportAndRecentsDoesNotReplayIt() {
        val intent = bugReportReplyIntent(context, id)
        assertEquals(id, intent.bugReportReplyId())
        assertTrue(!intent.filterEquals(bugReportReplyIntent(context, "other")))
        assertNull(intent.addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY).bugReportReplyId())
    }

    @Test fun backgroundSyncPostsOnlyTheMessageAndPersistsItsId() = runBlocking {
        val notifier = BugReportReplyNotifications(context)
        assumeTrue("Enable notifications for the test app", notifier.enabled())
        val manager = context.getSystemService(NotificationManager::class.java)
        fun active() = manager.activeNotifications.filter { it.tag == id }
        try {
            notifier.submitted(id)
            notifier.sync(listOf(report.copy(comments = listOf(status))), background = true)
            assertTrue(active().isEmpty())
            val inbox = listOf(report.copy(comments = listOf(reply, status)))
            notifier.sync(inbox, background = true)
            compose.waitUntil(5000) { active().isNotEmpty() }
            val item = active().single()
            assertEquals(reply.body, item.notification.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
            assertEquals(Notification.VISIBILITY_PRIVATE, item.notification.visibility)
            assertNotNull(item.notification.contentIntent)
            manager.cancel(id, item.id)
            compose.waitUntil(5000) { active().isEmpty() }
            BugReportReplyNotifications(context).sync(inbox)
            assertTrue(active().isEmpty())
        } finally {
            notifier.removed(id)
        }
    }

    @Test fun replyRequiresVisibleConsentEvenForLogsOnly() {
        compose.setContent {
            MaterialTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    BugReportThreadsSettings(
                        state = AndroidBugReportThreadsState(reports = listOf(report.copy(status = "open")), requestedReportId = id),
                        onReplyOpened = {}, onRefresh = {}, onNewReport = {}, onComment = { _, _, _, _ -> },
                        onClose = {}, onDelete = {},
                    )
                }
            }
        }
        compose.onNodeWithText(context.getString(R.string.bug_report_reply_include_logs)).performScrollTo().performClick()
        val send = compose.onNodeWithText(context.getString(R.string.bug_report_inbox_send))
        send.performScrollTo().assertIsNotEnabled()
        val terms = compose.onNodeWithText(context.getString(R.string.bug_report_terms_consent))
        terms.performScrollTo().assertIsDisplayed().performClick()
        send.performScrollTo().assertIsEnabled()
        terms.performScrollTo().performClick()
        send.assertIsNotEnabled()
    }

    @Test fun notificationOpensPrivateConversationEvenWhenReportsArriveLater() {
        val state = mutableStateOf(AndroidBugReportThreadsState())
        compose.setContent {
            MaterialTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    BugReportsSettings(AndroidPublishedBugsState(), {}, {}, {}, {}, state.value.requestedReportId) {
                        BugReportThreadsSettings(
                            state = state.value,
                            onReplyOpened = { state.value = state.value.copy(requestedReportId = null) },
                            onRefresh = {}, onNewReport = {}, onComment = { _, _, _, _ -> },
                            onClose = {}, onDelete = {},
                        )
                    }
                }
            }
        }
        compose.runOnIdle { state.value = AndroidBugReportThreadsState(requestedReportId = id, loading = true) }
        compose.waitUntil(5000) { state.value.requestedReportId == null }
        compose.runOnIdle {
            state.value = AndroidBugReportThreadsState(reports = listOf(
                report.copy(id = "other", title = "Other report"), report.copy(comments = listOf(reply)),
            ))
        }
        compose.onNodeWithText(reply.body).performScrollTo().assertIsDisplayed()
    }
}
