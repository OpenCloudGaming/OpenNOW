package com.opencloudgaming.opennow.xbox

import android.widget.Toast
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.*
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import com.opencloudgaming.opennow.InputEncoder
import com.opencloudgaming.opennow.R
import com.opencloudgaming.opennow.StreamKeyboardBar
import com.opencloudgaming.opennow.xbox.input.XboxTextPrompt

@Composable
internal fun XboxKeyboardDialog(prompt: XboxTextPrompt, finish: (String?) -> Unit) {
    var value by remember { mutableStateOf(TextFieldValue(prompt.initialText, TextRange(prompt.initialText.length))) }
    val focus = remember { FocusRequester() }
    val keyboardType = when (prompt.scope) {
        1 -> KeyboardType.Uri
        5 -> KeyboardType.Email
        29, 32 -> KeyboardType.Number
        31 -> KeyboardType.Password
        else -> KeyboardType.Text
    }
    val password = keyboardType == KeyboardType.Password
    AlertDialog(
        onDismissRequest = { finish(null) },
        properties = DialogProperties(securePolicy = if (password) SecureFlagPolicy.SecureOn else SecureFlagPolicy.Inherit),
        title = { Text(prompt.title.ifBlank { stringResource(R.string.stream_panel_keyboard) }, maxLines = 2) },
        text = {
            val ime = LocalSoftwareKeyboardController.current
            OutlinedTextField(
                value = value,
                onValueChange = { next ->
                    val text = prompt.truncate(next.text)
                    value = if (text == next.text) next else next.copy(text = text, composition = null)
                },
                modifier = Modifier.focusRequester(focus),
                placeholder = { Text(prompt.description, maxLines = 1) },
                singleLine = true,
                visualTransformation = if (password) PasswordVisualTransformation() else VisualTransformation.None,
                keyboardOptions = KeyboardOptions(keyboardType = keyboardType, imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { finish(value.text) }),
            )
            LaunchedEffect(focus) {
                focus.requestFocus()
                ime?.show()
            }
        },
        confirmButton = { TextButton(onClick = { finish(value.text) }) { Text(stringResource(R.string.action_send)) } },
        dismissButton = { TextButton(onClick = { finish(null) }) { Text(stringResource(R.string.action_cancel)) } },
    )
}

// Games advertising MKB also accept direct keystrokes without a ShowVirtualKeyboard transaction.
// Reject the whole edit if it cannot be represented, so a paste never sends partial text.
internal fun xboxKeyboardKeys(text: String): List<InputEncoder.TextKeySpec>? {
    if (text.length > 256) return null
    val keys = ArrayList<InputEncoder.TextKeySpec>(text.length + 1)
    for (char in text) {
        if (char == '\n' || char == '\r') return null
        keys.add(InputEncoder.mapTextCharToKeySpec(char) ?: return null)
    }
    keys.add(InputEncoder.mapTextCharToKeySpec('\n')!!)
    return keys
}

@Composable
internal fun XboxKeyboardBar(
    modifier: Modifier,
    send: (List<InputEncoder.TextKeySpec>) -> Boolean,
    close: () -> Unit,
) {
    var value by remember { mutableStateOf(TextFieldValue()) }
    val context = LocalContext.current
    StreamKeyboardBar(
        value = value, onValueChange = { value = it }, modifier = modifier,
        clearConfirmationEnabled = false, onDisableClearConfirmation = {},
        onClear = { value = TextFieldValue() },
        onEnter = {
            val keys = xboxKeyboardKeys(value.text)
            if (keys == null) {
                Toast.makeText(context, R.string.xbox_keyboard_unsupported, Toast.LENGTH_SHORT).show()
            } else if (send(keys)) value = TextFieldValue()
        },
        onEsc = { send(listOf(InputEncoder.TextKeySpec(0x1b, 0x01))) },
        onDone = close,
    )
}
