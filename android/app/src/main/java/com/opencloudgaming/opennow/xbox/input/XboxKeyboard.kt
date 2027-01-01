package com.opencloudgaming.opennow.xbox.input

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.serialization.json.*

internal class XboxTextPrompt(
    val id: String,
    val title: String,
    val description: String,
    val scope: Int,
    private val limit: Int,
    defaultText: String,
) {
    val initialText = truncate(defaultText)

    fun truncate(text: String): String {
        if (limit <= 0 || text.length <= limit) return text
        val end = if (text[limit - 1].isHighSurrogate()) limit - 1 else limit
        return text.substring(0, end)
    }
}

// Both incoming events and dialog actions are serialized on the session's main dispatcher.
internal class XboxKeyboard(private val send: (String) -> Unit) {
    var pending by mutableStateOf<XboxTextPrompt?>(null)
        private set

    fun receive(id: String, content: String?) {
        if (id.isBlank()) return
        if (content == null) {
            if (pending?.id == id) pending = null
            return
        }
        if (pending?.id == id) return
        val fields = runCatching { Json.parseToJsonElement(content).jsonObject }.getOrNull()
        fun field(name: String) = (fields?.get(name) as? JsonPrimitive)?.contentOrNull.orEmpty()
        pending?.let { finish(it, null) }
        pending = XboxTextPrompt(
            id, field("TitleText"), field("DescriptionText"),
            field("InputScope").toIntOrNull() ?: 0,
            field("MaxLength").toIntOrNull() ?: 0,
            field("DefaultText"),
        )
    }

    fun finish(prompt: XboxTextPrompt, text: String?) {
        if (pending !== prompt) return
        pending = null
        send(buildJsonObject {
            put("type", if (text == null) "ReceiverCancel" else "TransactionComplete")
            put("id", prompt.id)
            put("cv", "")
            if (text != null) put("content", buildJsonObject { put("Text", prompt.truncate(text)) }.toString())
        }.toString())
    }
}
