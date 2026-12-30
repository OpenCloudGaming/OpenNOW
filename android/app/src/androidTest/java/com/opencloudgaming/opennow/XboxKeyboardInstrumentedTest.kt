package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import com.opencloudgaming.opennow.xbox.XboxKeyboardBar
import com.opencloudgaming.opennow.xbox.XboxKeyboardDialog
import com.opencloudgaming.opennow.xbox.input.XboxKeyboard
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test

class XboxKeyboardInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()
    private val replies = mutableListOf<JSONObject>()
    private val keyboard = XboxKeyboard { replies.add(JSONObject(it)) }

    @Test fun gamePromptAcceptsImeDoneAndHonorsLimit() {
        keyboard.receive("a", """{"TitleText":"Name","DefaultText":"abc","MaxLength":5}""")
        val prompt = requireNotNull(keyboard.pending)
        compose.setContent { XboxKeyboardDialog(prompt) { keyboard.finish(prompt, it) } }
        compose.onNodeWithText("Name").assertExists()
        val field = compose.onNode(hasSetTextAction())
        field.assertIsFocused().assertTextContains("abc")
        field.performTextReplacement("玉🎮xyZ")
        field.performImeAction()
        compose.runOnIdle {
            keyboard.finish(prompt, null)
            val reply = replies.single()
            assertEquals("TransactionComplete", reply.getString("type"))
            assertEquals("a", reply.getString("id"))
            assertEquals("玉🎮xy", JSONObject(reply.getString("content")).getString("Text"))
        }
    }

    @Test fun manualKeyboardSendsKeystrokesWithoutOpeningAnXboxTransaction() {
        val sent = mutableListOf<List<InputEncoder.TextKeySpec>>()
        compose.setContent {
            XboxKeyboardBar(androidx.compose.ui.Modifier, send = { sent.add(it) }, close = {})
        }
        val field = compose.onNode(hasSetTextAction())
        field.performTextReplacement("Hi!")
        field.performImeAction()
        compose.runOnIdle {
            assertEquals(listOf(72, 73, 49, 13), sent.single().map { it.keycode })
            assertEquals(listOf(true, false, true, false), sent.single().map { it.shift })
        }
    }

    @Test fun replacedAndWithdrawnPromptsCannotSubmit() {
        keyboard.receive("a", """{"MaxLength":2,"DefaultText":"a🎮"}""")
        val first = requireNotNull(keyboard.pending)
        assertEquals("a", first.initialText)
        keyboard.receive("b", "{}")
        val second = requireNotNull(keyboard.pending)
        keyboard.receive("a", null)
        keyboard.finish(first, "stale")
        assertSame(second, keyboard.pending)
        keyboard.receive("b", null)
        assertNull(keyboard.pending)
        keyboard.finish(second, "stale")
        assertEquals("a", replies.single().getString("id"))
        assertEquals("ReceiverCancel", replies.single().getString("type"))
        assertFalse(replies.single().has("content"))
    }
}
