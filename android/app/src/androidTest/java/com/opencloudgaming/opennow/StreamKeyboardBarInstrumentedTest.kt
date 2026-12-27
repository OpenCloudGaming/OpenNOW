package com.opencloudgaming.opennow

import android.content.ClipData
import android.content.ClipboardManager
import android.view.WindowManager.LayoutParams
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.core.content.getSystemService
import androidx.test.filters.SdkSuppress
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

class StreamKeyboardBarInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Suppress("DEPRECATION") // Match the activity manifest.
    @SdkSuppress(minSdkVersion = 30)
    @Test fun reopeningKeyboardSuppressesWindowPanOnlyWhileEditing() {
        val window = compose.activity.window
        val original = LayoutParams.SOFT_INPUT_ADJUST_RESIZE or LayoutParams.SOFT_INPUT_STATE_HIDDEN
        compose.runOnUiThread {
            applyOpenNowSystemBars(window, immersive = true)
            window.setSoftInputMode(original)
        }
        val open = mutableStateOf(false)
        showKeyboard(mutableStateOf(TextFieldValue()), open)
        repeat(2) {
            compose.runOnIdle { open.value = true }
            compose.runOnIdle {
                assertEquals(LayoutParams.SOFT_INPUT_ADJUST_NOTHING or LayoutParams.SOFT_INPUT_STATE_HIDDEN,
                    window.attributes.softInputMode)
            }
            compose.runOnIdle { open.value = false }
            compose.runOnIdle { assertEquals(original, window.attributes.softInputMode) }
        }
    }

    @Test fun atKeyReplacesTheSelectedTextThroughTheKeyboardEditPath() {
        val draft = mutableStateOf(TextFieldValue("user?example.com", TextRange(4, 5)))
        showKeyboard(draft)
        compose.onNodeWithText("@").performClick()
        compose.runOnIdle {
            assertEquals("user@example.com", draft.value.text)
            assertEquals(TextRange(5), draft.value.selection)
        }
    }

    @Test fun softKeyboardAndClipboardDeliverAllVerificationDigitsToTheEditor() {
        val draft = mutableStateOf(TextFieldValue())
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val clipboard = checkNotNull(context.getSystemService<ClipboardManager>())
        showKeyboard(draft)

        val editor = compose.onNode(hasSetTextAction())
        val code = "700118"
        editor.performClick()
        code.forEach { editor.performTextInput(it.toString()) }
        compose.runOnIdle { assertEquals(code, draft.value.text) }

        editor.performTextClearance()
        // An IME clipboard tile commits the whole string in one input change.
        editor.performTextInput(code)
        compose.runOnIdle { assertEquals(code, draft.value.text) }

        editor.performTextClearance()
        compose.runOnIdle { clipboard.setPrimaryClip(ClipData.newPlainText("Verification code", code)) }
        editor.performSemanticsAction(SemanticsActions.PasteText)
        compose.runOnIdle { assertEquals(code, draft.value.text) }
    }

    private fun showKeyboard(
        draft: MutableState<TextFieldValue>,
        open: MutableState<Boolean> = mutableStateOf(true),
    ) {
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                Box(Modifier.fillMaxSize()) {
                    if (open.value) AnimatedLaunchOverlay(Modifier.align(Alignment.BottomCenter).imePadding()) {
                        StreamKeyboardBar(
                            value = draft.value,
                            onValueChange = { draft.value = it },
                            clearConfirmationEnabled = false,
                            onClear = {},
                            onDisableClearConfirmation = {},
                            onEnter = {},
                            onEsc = {},
                            onDone = {},
                        )
                    }
                }
            }
        }
    }
}
