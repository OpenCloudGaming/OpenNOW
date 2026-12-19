package com.opencloudgaming.opennow

import androidx.compose.runtime.Immutable
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MultipartBody
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

internal const val ANDROID_BUG_REPORT_TERMS_VERSION = "2026-09-18"
internal const val ANDROID_BUG_REPORT_REPORTER_HEADER = "X-Bug-Report-Reporter-Id"
private const val MAX_BUG_REPORT_THREAD_RESPONSE_CHARS = 512 * 1024

@Immutable
data class AndroidBugReportComment(
    val id: String,
    val authorRole: String,
    val kind: String,
    val body: String,
    val createdAt: Long,
    val files: List<String> = emptyList(),
)

@Immutable
data class AndroidBugReportThread(
    val id: String,
    val title: String,
    val description: String,
    val status: String,
    val resolutionNote: String,
    val versionName: String,
    val versionCode: String,
    val kind: String,
    val area: String,
    val frequency: String,
    val impact: String,
    val files: List<String>,
    val createdAt: Long,
    val updatedAt: Long,
    val comments: List<AndroidBugReportComment>,
)

internal fun androidBugReportThreadClosed(status: String): Boolean =
    status in setOf("completed", "not_reproducible", "wont_fix", "closed_by_reporter")

@Immutable
data class AndroidBugReportThreadsState(
    val requestedReportId: String? = null,
    val loading: Boolean = false,
    val reports: List<AndroidBugReportThread> = emptyList(),
    val postingReportId: String? = null,
    val changingReportId: String? = null,
    val error: String? = null,
    /** Set only when [error] belongs to a reply composer rather than the inbox refresh. */
    val errorReportId: String? = null,
    val actionError: String? = null,
    val actionErrorReportId: String? = null,
    val lastRefreshElapsedMs: Long? = null,
)

internal suspend fun closeAndroidBugReport(
    http: OkHttpClient,
    reporterId: String,
    reportId: String,
    endpoint: String = ANDROID_BUG_REPORT_ENDPOINT,
): AndroidBugReportThread {
    val body = mutateAndroidBugReport(http, reporterId, reportId, endpoint, close = true)
    return parseAndroidBugReportThreadResponse(body)
        ?: throw AndroidBugReportUploadException(
            serverCode = "INVALID_RESPONSE",
            retryable = false,
            message = "The bug report service returned an invalid conversation.",
        )
}

internal suspend fun deleteAndroidBugReport(
    http: OkHttpClient,
    reporterId: String,
    reportId: String,
    endpoint: String = ANDROID_BUG_REPORT_ENDPOINT,
) {
    mutateAndroidBugReport(http, reporterId, reportId, endpoint, close = false)
}

private suspend fun mutateAndroidBugReport(
    http: OkHttpClient,
    reporterId: String,
    reportId: String,
    endpoint: String,
    close: Boolean,
): String = withContext(Dispatchers.IO) {
    require(reporterId.matches(Regex("^br1_[0-9a-f]{64}$"))) { "Bug report installation ID is invalid" }
    val cleanReportId = reportId.trim()
    require(cleanReportId.isNotBlank() && cleanReportId.length <= 160) { "Bug report ID is unavailable" }
    val url = endpoint.toHttpUrl().newBuilder().addPathSegment(cleanReportId).apply {
        if (close) addPathSegment("close")
    }.build()
    val request = Request.Builder()
        .url(url)
        .header("Accept", "application/json")
        .header(ANDROID_BUG_REPORT_REPORTER_HEADER, reporterId)
        .apply {
            if (close) post("".toRequestBody()) else delete()
        }
        .build()
    http.newCall(request).execute().use { response ->
        val body = response.body.string().take(MAX_BUG_REPORT_THREAD_RESPONSE_CHARS)
        if (!response.isSuccessful) {
            val serverError = parseAndroidBugReportServerError(body, response.code)
            throw AndroidBugReportUploadException(serverError.code, serverError.retryable, serverError.message)
        }
        body
    }
}

internal suspend fun fetchAndroidBugReportThreads(
    http: OkHttpClient,
    reporterId: String,
    endpoint: String = ANDROID_BUG_REPORT_ENDPOINT,
): List<AndroidBugReportThread> = withContext(Dispatchers.IO) {
    require(reporterId.matches(Regex("^br1_[0-9a-f]{64}$"))) { "Bug report installation ID is invalid" }
    val request = Request.Builder()
        .url(endpoint)
        .header("Accept", "application/json")
        .header(ANDROID_BUG_REPORT_REPORTER_HEADER, reporterId)
        .get()
        .build()
    http.newCall(request).execute().use { response ->
        val body = response.body.string().take(MAX_BUG_REPORT_THREAD_RESPONSE_CHARS)
        if (!response.isSuccessful) {
            val serverError = parseAndroidBugReportServerError(body, response.code)
            throw AndroidBugReportUploadException(serverError.code, serverError.retryable, serverError.message)
        }
        parseAndroidBugReportThreads(body)
    }
}

internal fun buildAndroidBugReportCommentRequest(
    reporterId: String,
    reportId: String,
    comment: String,
    files: List<AndroidBugReportAttachment> = emptyList(),
    endpoint: String = ANDROID_BUG_REPORT_ENDPOINT,
): Request {
    require(reporterId.matches(Regex("^br1_[0-9a-f]{64}$"))) { "Bug report installation ID is invalid" }
    val cleanReportId = reportId.trim()
    require(cleanReportId.isNotBlank() && cleanReportId.length <= 160) { "Bug report ID is unavailable" }
    val cleanComment = comment.trim()
    require(cleanComment.isNotBlank() || files.isNotEmpty()) { "Write a reply or attach files first" }
    require(cleanComment.length <= 3_000) { "Comments must be 3000 characters or fewer" }
    val url = endpoint.toHttpUrl().newBuilder()
        .addPathSegment(cleanReportId)
        .addPathSegment("comments")
        .build()
    val requestBody = if (files.isEmpty()) {
        buildJsonObject {
            put("reporterId", reporterId)
            put("comment", cleanComment)
            put("termsAccepted", true)
            put("termsVersion", ANDROID_BUG_REPORT_TERMS_VERSION)
        }.toString().toRequestBody("application/json; charset=utf-8".toMediaType())
    } else {
        MultipartBody.Builder().setType(MultipartBody.FORM)
            .addFormDataPart("reporterId", reporterId)
            .addFormDataPart("comment", cleanComment)
            .addFormDataPart("termsAccepted", "true")
            .addFormDataPart("termsVersion", ANDROID_BUG_REPORT_TERMS_VERSION)
            .addBugReportAttachments(files)
            .build()
    }
    return Request.Builder()
        .url(url)
        .header("Accept", "application/json")
        .header(ANDROID_BUG_REPORT_REPORTER_HEADER, reporterId)
        .post(requestBody)
        .build()
}

internal suspend fun postAndroidBugReportComment(
    http: OkHttpClient,
    reporterId: String,
    reportId: String,
    comment: String,
    endpoint: String = ANDROID_BUG_REPORT_ENDPOINT,
    files: List<AndroidBugReportAttachment> = emptyList(),
): AndroidBugReportThread = withContext(Dispatchers.IO) {
    val request = buildAndroidBugReportCommentRequest(reporterId, reportId, comment, files, endpoint)
    http.newCall(request).execute().use { response ->
        val body = response.body.string().take(MAX_BUG_REPORT_THREAD_RESPONSE_CHARS)
        if (!response.isSuccessful) {
            val serverError = parseAndroidBugReportServerError(body, response.code)
            throw AndroidBugReportUploadException(serverError.code, serverError.retryable, serverError.message)
        }
        parseAndroidBugReportThreadResponse(body)
            ?: throw AndroidBugReportUploadException(
                serverCode = "INVALID_RESPONSE",
                retryable = false,
                message = "The bug report service returned an invalid conversation.",
            )
    }
}

internal fun parseAndroidBugReportThreads(body: String): List<AndroidBugReportThread> {
    try {
        val root = OpenNowJson.parseToJsonElement(body).jsonObject
        val data = root["data"]?.jsonObject
            ?: throw IllegalArgumentException("Missing response data")
        val reports = data["reports"]?.jsonArray
            ?: throw IllegalArgumentException("Missing reports")
        return reports.mapNotNull { element ->
            runCatching { parseAndroidBugReportThread(element.jsonObject) }.getOrNull()
        }
    } catch (error: AndroidBugReportUploadException) {
        throw error
    } catch (error: Throwable) {
        throw AndroidBugReportUploadException(
            serverCode = "INVALID_RESPONSE",
            retryable = true,
            message = "The bug report service returned an invalid inbox.",
        )
    }
}

internal fun parseAndroidBugReportThreadResponse(body: String): AndroidBugReportThread? = runCatching {
    val root = OpenNowJson.parseToJsonElement(body).jsonObject
    root["data"]?.jsonObject?.let(::parseAndroidBugReportThread)
}.getOrNull()

private fun parseAndroidBugReportThread(json: JsonObject): AndroidBugReportThread? {
    val id = json.serverText("id")?.takeIf(String::isNotBlank) ?: return null
    val createdAt = json.serverLong("createdAt") ?: 0L
    return AndroidBugReportThread(
        id = id.take(160),
        title = json.serverText("title").orEmpty().ifBlank { "Bug report" }.take(180),
        description = json.serverText("description").orEmpty().take(8_000),
        status = json.serverText("status").orEmpty().ifBlank { "open" }.take(40),
        resolutionNote = json.serverText("resolutionNote").orEmpty().take(3_000),
        versionName = json.serverText("versionName").orEmpty().take(80),
        versionCode = json.serverText("versionCode").orEmpty().take(40),
        kind = json.serverText("kind").orEmpty().ifBlank { "bug" }.take(40),
        area = json.serverText("area").orEmpty().ifBlank { "other" }.take(40),
        frequency = json.serverText("frequency").orEmpty().ifBlank { "not_sure" }.take(40),
        impact = json.serverText("impact").orEmpty().ifBlank { "normal" }.take(40),
        files = json["files"]?.jsonArray.orEmpty().mapNotNull { element ->
            runCatching { element.jsonObject.takeIf { it.serverText("commentId").isNullOrBlank() }?.serverText("name")?.take(180) }.getOrNull()
        },
        createdAt = createdAt,
        updatedAt = json.serverLong("updatedAt") ?: createdAt,
        comments = json["comments"]?.jsonArray.orEmpty().mapNotNull { element ->
            val comment = runCatching { element.jsonObject }.getOrNull() ?: return@mapNotNull null
            val commentId = comment.serverText("id")?.takeIf(String::isNotBlank) ?: return@mapNotNull null
            val commentFiles = comment["files"]?.jsonArray.orEmpty().mapNotNull { file ->
                runCatching { file.jsonObject.serverText("name")?.take(180) }.getOrNull()
            }
            val commentBody = comment.serverText("body").orEmpty()
            if (commentBody.isBlank() && commentFiles.isEmpty()) return@mapNotNull null
            AndroidBugReportComment(
                id = commentId.take(160),
                authorRole = comment.serverText("authorRole").orEmpty().take(20),
                kind = comment.serverText("kind").orEmpty().take(20),
                body = commentBody.take(3_000),
                files = commentFiles,
                createdAt = comment.serverLong("createdAt") ?: 0L,
            )
        },
    )
}

private fun JsonObject.serverText(key: String): String? =
    get(key)?.let { runCatching { it.jsonPrimitive.contentOrNull }.getOrNull() }?.trim()

private fun JsonObject.serverLong(key: String): Long? =
    get(key)?.let { runCatching { it.jsonPrimitive.longOrNull }.getOrNull() }
