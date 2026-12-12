package com.opencloudgaming.opennow

import android.content.Context
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import androidx.annotation.ChecksSdkIntAtLeast
import androidx.annotation.RequiresApi
import com.google.mlkit.genai.common.DownloadStatus
import com.google.mlkit.genai.common.FeatureStatus
import com.google.mlkit.genai.common.GenAiException
import com.google.mlkit.genai.common.GenAiException.ErrorCode
import com.google.mlkit.genai.prompt.Generation
import com.google.mlkit.genai.prompt.ImagePart
import com.google.mlkit.genai.prompt.TextPart
import com.google.mlkit.genai.prompt.generateContentRequest
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlin.math.roundToInt

private const val MAX_HUD_BUTTONS = 12
private const val MAX_REFERENCE_DIMENSION = 1024
private const val HUD_SUPPORT_CHECK_TIMEOUT_MS = 5_000L
private val hudActionIds = setOf(
    "mouse_left", "mouse_right", "mouse_middle", "space", "shift_left", "ctrl_left",
    "alt_left", "escape", "tab", "enter", "arrow_up", "arrow_down", "arrow_left", "arrow_right",
) + ('a'..'z').map { "letter_$it" } + (0..9).map { "digit_$it" }

@Serializable
internal data class GeneratedHudButton(val label: String, val actionId: String, val x: Float, val y: Float)

internal fun parseGeneratedHud(response: String): List<GeneratedHudButton> {
    val json = response.trim().removePrefix("```json").removePrefix("```").removeSuffix("```").trim()
    if (json.length !in 2..4096) return emptyList()
    return runCatching { Json.decodeFromString<List<GeneratedHudButton>>(json) }.getOrDefault(emptyList())
        .asSequence()
        .filter { it.actionId in hudActionIds && it.x in 0f..1f && it.y in 0f..1f }
        .map { it.copy(label = TouchButtonAppearance(label = it.label).normalized().label) }
        .filter { it.label.isNotBlank() }
        .distinctBy { it.x to it.y }
        .take(MAX_HUD_BUTTONS)
        .toList()
}

internal fun AndroidTouchSettings.withGeneratedHud(hud: List<GeneratedHudButton>): AndroidTouchSettings {
    val base = keyboardButtons.fold(this) { settings, button -> settings.withKeyboardButtonRemoved(button.id) }
    return hud.fold(base.withControlVisible(TouchControlGroup.LeftStick, true)) { settings, item ->
        val button = newKeyboardOverlayButton(item.actionId)
            ?.copy(relativePosition = TouchOffset(item.x, item.y)) ?: return@fold settings
        settings.withKeyboardButtonAdded(button)
            .withButtonAppearance(button.appearanceKey(), TouchButtonAppearance(label = item.label))
    }
}

@ChecksSdkIntAtLeast(api = Build.VERSION_CODES.P)
internal fun hasGameTouchHudRequiredSdk(): Boolean = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P

internal suspend fun isGameTouchHudSupported(): Boolean {
    if (!hasGameTouchHudRequiredSdk()) return false
    return try {
        withTimeoutOrNull(HUD_SUPPORT_CHECK_TIMEOUT_MS) {
            val model = Generation.getClient()
            try {
                when (model.checkStatus()) {
                    FeatureStatus.AVAILABLE, FeatureStatus.DOWNLOADABLE, FeatureStatus.DOWNLOADING -> true
                    else -> false
                }
            } finally {
                model.close()
            }
        } ?: false
    } catch (cancel: CancellationException) {
        throw cancel
    } catch (_: Exception) {
        false
    }
}

internal class HudModelUnavailable(cause: Throwable? = null) : IllegalStateException(cause)
internal class HudModelDownloading : IllegalStateException()

@RequiresApi(Build.VERSION_CODES.P)
internal suspend fun generateGameTouchHud(
    context: Context,
    screenshot: Uri,
    gameTitle: String,
    pcBindings: String,
    onDownloadStarted: () -> Unit,
): List<GeneratedHudButton> {
    val model = Generation.getClient()
    try {
        when (model.checkStatus()) {
            FeatureStatus.AVAILABLE -> Unit
            FeatureStatus.DOWNLOADABLE -> {
                onDownloadStarted()
                val terminal = model.download().first {
                    it is DownloadStatus.DownloadCompleted || it is DownloadStatus.DownloadFailed
                }
                if (terminal is DownloadStatus.DownloadFailed) throw terminal.e
            }
            FeatureStatus.DOWNLOADING -> throw HudModelDownloading()
            else -> throw HudModelUnavailable()
        }
        val bitmap = withContext(Dispatchers.IO) {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.contentResolver, screenshot)) { decoder, info, _ ->
                val size = info.size
                val scale = minOf(1f, MAX_REFERENCE_DIMENSION.toFloat() / maxOf(size.width, size.height))
                decoder.setTargetSize((size.width * scale).roundToInt().coerceAtLeast(1),
                    (size.height * scale).roundToInt().coerceAtLeast(1))
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
        }
        val prompt = """
            Create a keyboard and mouse touch overlay for the PC game named below using this screenshot
            of its mobile game's controls as a positional reference. Include only visible gameplay
            buttons with a plausible PC binding. Skip game artwork, status indicators, menus outside
            gameplay, and the movement stick, which already exists in the overlay.
            Use generic action labels up to 12 characters, such as Jump, Aim, Fire or Reload.
            Coordinates are button centers, from left to right and top to bottom, normalized to 0..1.
            Return only a JSON array with at most $MAX_HUD_BUTTONS entries. Each entry must have
            "label" (string), "actionId" (string), "x" (number), and "y" (number).
            Use only these action IDs: ${hudActionIds.joinToString()}.
            Game: ${gameTitle.take(100)}
            User's PC key bindings, if provided: ${pcBindings.take(320)}
        """.trimIndent()
        val response = model.generateContent(generateContentRequest(ImagePart(bitmap), TextPart(prompt)) {
            temperature = 0.2f
            maxOutputTokens = 900
        })
        val buttons = parseGeneratedHud(response.candidates.firstOrNull()?.text.orEmpty())
        check(buttons.isNotEmpty())
        return buttons
    } catch (failure: GenAiException) {
        when (failure.errorCode) {
            ErrorCode.NOT_AVAILABLE,
            ErrorCode.NOT_SUPPORTED,
            ErrorCode.NEEDS_SYSTEM_UPDATE,
            ErrorCode.AICORE_INCOMPATIBLE -> throw HudModelUnavailable(failure)
            else -> throw failure
        }
    } finally {
        model.close()
    }
}
