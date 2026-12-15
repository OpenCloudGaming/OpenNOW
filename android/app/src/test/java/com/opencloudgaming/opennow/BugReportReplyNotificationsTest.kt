package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class BugReportReplyNotificationsTest {
    private fun thread(vararg comments: String) = parseAndroidBugReportThreadResponse(
        """{"data":{"id":"one","status":"completed","updatedAt":900,"resolutionNote":"Done",
            "comments":[${comments.joinToString(",")}]}}""",
    )!!

    private val reply = """{"id":"reply","authorRole":"admin","kind":"comment","body":"Can you try again?","createdAt":100}"""
    private val status = """{"id":"closed","authorRole":"admin","kind":"status","body":"Marked as completed.","createdAt":200}"""

    @Test fun firstSyncIsQuietButAFreshSubmissionCanReceiveAnImmediateReply() {
        val report = thread(reply, status)
        val history = report.replyUpdate(null)
        assertNull(history.latest)
        assertEquals(setOf("reply"), history.seen)
        assertNull(report.replyUpdate(history.seen).latest)
        assertEquals("reply", report.replyUpdate(emptySet()).latest?.id)
    }

    @Test fun onlyExplicitAdminMessagesQualify() {
        val report = thread(
            status,
            """{"id":"self","authorRole":"reporter","kind":"comment","body":"Thanks."}""",
            """{"id":"missing-kind","authorRole":"admin","body":"Something changed."}""",
            """{"id":"missing-author","kind":"comment","body":"Unattributed."}""",
            """{"id":"blank","authorRole":"admin","kind":"comment","body":" "}""",
            """{"id":"note","authorRole":"admin","kind":"note","body":"Internal."}""",
        )
        assertEquals(BugReportReplyUpdate(emptySet(), null), report.replyUpdate(emptySet()))
    }

    @Test fun batchesNewMessagesPerReportAndDoesNotReplayAfterStaleResponses() {
        val attachment = """{"id":"file","authorRole":"admin","kind":"comment","files":[{"name":"test.png"}],"createdAt":100}"""
        val newer = thread(reply, attachment, status)
        val update = newer.replyUpdate(emptySet())
        assertEquals("file", update.latest?.id)
        assertEquals(setOf("reply", "file"), update.seen)
        val stale = thread(reply).replyUpdate(update.seen)
        assertNull(stale.latest)
        assertNull(newer.replyUpdate(stale.seen).latest)
    }

    @Test fun aStatusChangeDoesNotRepeatAnEarlierMessage() {
        val previous = thread(reply).replyUpdate(emptySet())
        assertNull(thread(reply, status).replyUpdate(previous.seen).latest)
    }
}
