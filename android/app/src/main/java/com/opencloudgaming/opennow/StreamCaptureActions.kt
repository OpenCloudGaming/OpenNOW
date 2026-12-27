package com.opencloudgaming.opennow

import android.Manifest
import android.content.pm.PackageManager
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal data class StreamCaptureActions(
    val recordingPhase: StreamRecorderPhase?,
    val screenshotEnabled: Boolean,
    val screenshotBusy: Boolean,
    val onScreenshot: () -> Unit,
    val onRecordingToggle: () -> Unit,
)

private data class RecordingRequest(val fileName: String, val options: StreamSettings)

@Composable
internal fun rememberStreamCaptureActions(
    client: StreamCaptureController,
    sessionId: String?,
    streamReady: Boolean,
    gameTitle: String?,
    settings: AppSettings,
    onFolderSelected: (String) -> Unit,
): StreamCaptureActions = key(client, sessionId) {
    // Session-scoped launchers and jobs cannot start a recording for a replacement game.
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    val ready by rememberUpdatedState(streamReady && sessionId != null)
    val screenshot = rememberStreamScreenshotAction(
        client, sessionId, streamReady, gameTitle, settings.recordingDirectoryUri, onFolderSelected,
    )
    val phase by client.recordingPhase.collectAsStateWithLifecycle()
    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) client.stopPersonalRecordingInBackground()
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    LaunchedEffect(client) {
        client.recordingError.collect { error ->
            if (!error.isNullOrBlank()) {
                val message = if (client.recordingPhase.value == StreamRecorderPhase.Interrupted) {
                    R.string.stream_record_inputs_interrupted
                } else R.string.stream_record_failed
                Toast.makeText(context, message, Toast.LENGTH_LONG).show()
            }
        }
    }

    var pending by remember { mutableStateOf<RecordingRequest?>(null) }
    fun startInFolder(folder: String) {
        val request = pending ?: return
        scope.launch {
            var createdUri: Uri? = null
            var started = false
            try {
                val uri = withContext(Dispatchers.IO) {
                    StreamCaptureDestination.createFile(context, folder, request.fileName).also { createdUri = it }
                }
                if (ready && lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) {
                    started = client.startStreamRecording(uri, request.options)
                    if (!started && client.recordingError.value.isNullOrBlank()) {
                        Toast.makeText(context, R.string.stream_record_unavailable, Toast.LENGTH_LONG).show()
                    }
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                Toast.makeText(context, R.string.stream_record_folder_failed, Toast.LENGTH_LONG).show()
            } finally {
                if (!started) {
                    withContext(NonCancellable + Dispatchers.IO) {
                        createdUri?.let { runCatching { context.contentResolver.delete(it, null, null) } }
                    }
                }
                pending = null
            }
        }
    }

    val folderPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        if (pending == null || !ready || uri == null) {
            pending = null
        } else if (StreamCaptureDestination.rememberFolder(context, uri)) {
            onFolderSelected(uri.toString())
            startInFolder(uri.toString())
        } else {
            pending = null
            Toast.makeText(context, R.string.stream_record_folder_permission_failed, Toast.LENGTH_LONG).show()
        }
    }
    fun chooseOutput() {
        val folder = settings.recordingDirectoryUri
        if (!ready) pending = null
        else if (folder != null) startInFolder(folder)
        else if (!StreamCaptureDestination.launchFolderPicker(context, folderPicker)) pending = null
    }
    fun missingPermissions(options: StreamSettings) = buildList {
        if (options.recordingMicrophoneEnabled) add(Manifest.permission.RECORD_AUDIO)
        if (options.recordingCameraEnabled) add(Manifest.permission.CAMERA)
    }.filter { ContextCompat.checkSelfPermission(context, it) != PackageManager.PERMISSION_GRANTED }

    val permissions = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        val request = pending ?: return@rememberLauncherForActivityResult
        if (missingPermissions(request.options).isEmpty()) chooseOutput()
        else {
            pending = null
            Toast.makeText(context, R.string.stream_record_inputs_permission_denied, Toast.LENGTH_LONG).show()
        }
    }
    fun toggleRecording() {
        when (client.recordingPhase.value) {
            StreamRecorderPhase.Recording -> return client.stopStreamRecording()
            StreamRecorderPhase.Starting, StreamRecorderPhase.Finalizing -> return
            else -> Unit
        }
        if (!ready || screenshot.busy || pending != null) return
        val options = settings.stream
        if (!client.canStartStreamRecording()) {
            Toast.makeText(context, R.string.stream_record_unavailable, Toast.LENGTH_LONG).show()
        } else if (options.recordingCameraEnabled && !context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) {
            Toast.makeText(context, R.string.stream_record_camera_unavailable, Toast.LENGTH_LONG).show()
        } else {
            pending = RecordingRequest(streamCaptureFileName(gameTitle, "mp4"), options)
            val missing = missingPermissions(options)
            if (missing.isEmpty()) chooseOutput() else permissions.launch(missing.toTypedArray())
        }
    }
    StreamCaptureActions(
        recordingPhase = if (pending != null) StreamRecorderPhase.Starting else phase,
        screenshotEnabled = ready && !screenshot.busy && pending == null,
        screenshotBusy = screenshot.busy,
        onScreenshot = { if (pending == null) screenshot.capture() },
        onRecordingToggle = ::toggleRecording,
    )
}
