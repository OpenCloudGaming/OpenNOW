package com.opencloudgaming.opennow

import android.content.Context
import android.net.Uri
import android.os.SystemClock
import kotlinx.coroutines.flow.MutableStateFlow
import org.webrtc.AudioTrack
import org.webrtc.AudioTrackSink
import org.webrtc.EglBase
import java.nio.ByteBuffer

/** Captures the video layer and decoded game PCM. Each transport serializes track JNI with peer disposal. */
internal class StreamCaptureController(
    private val appContext: Context,
    private val eglBase: EglBase,
    private val renderer: () -> StreamVideoSurface?,
    private val sourceSettings: () -> StreamSettings,
    private val requestAudioUpdate: () -> Unit,
) : AudioTrackSink {
    private var recordingAudioTrack: AudioTrack? = null
    // UI actions must never share a monitor with blocking audio track JNI.
    private val recordingLock = Any()
    @Volatile var activeRecorder: AndroidStreamRecorder? = null
        private set
    @Volatile private var streamRecorderForShutdown: AndroidStreamRecorder? = null
    internal val recordingPhase = MutableStateFlow<StreamRecorderPhase?>(null)
    internal val recordingError = MutableStateFlow<String?>(null)

    override fun onData(
        audioData: ByteBuffer,
        bitsPerSample: Int,
        sampleRate: Int,
        numberOfChannels: Int,
        numberOfFrames: Int,
        absoluteCaptureTimestampMs: Long,
    ) {
        activeRecorder?.queueAudio(
            audioData,
            bitsPerSample,
            sampleRate,
            numberOfChannels,
            SystemClock.elapsedRealtimeNanos(),
        )
    }

    suspend fun captureStreamScreenshot(): android.graphics.Bitmap =
        checkNotNull(renderer()) { "No active video renderer" }.captureScreenshot()

    fun canStartStreamRecording(): Boolean {
        val activeRenderer = renderer()
        val unavailableReason = when {
            activeRenderer == null || !activeRenderer.acceptingFrames -> "no active video renderer"
            !activeRenderer.supportsDirectRecording -> "active video renderer uses the HDR path"
            activeRenderer.currentDecodedSize() == null -> "no decoded SDR frame size yet"
            else -> null
        }
        if (unavailableReason != null) NativeInputDiagnostics.add("stream recording unavailable: $unavailableReason")
        return unavailableReason == null
    }

    fun startStreamRecording(outputUri: Uri, recordingSettings: StreamSettings): Boolean = synchronized(recordingLock) {
        if (activeRecorder != null) return false
        if (recordingPhase.value in setOf(StreamRecorderPhase.Starting, StreamRecorderPhase.Recording, StreamRecorderPhase.Finalizing)) return false
        val activeRenderer = renderer() ?: return false
        if (!canStartStreamRecording()) return false
        val (width, height) = activeRenderer.currentDecodedSize() ?: return false
        recordingError.value = null
        streamRecorderForShutdown = null
        val settings = sourceSettings()
        val sourceFps = settings.fps.coerceAtLeast(1)
        val recordingFps = (recordingSettings.recordingFps.takeIf { it > 0 } ?: sourceFps.coerceAtMost(60))
            .coerceAtMost(sourceFps).coerceIn(1, 60)
        val recorder = try {
            AndroidStreamRecorder(
                context = appContext,
                sharedContext = eglBase.eglBaseContext,
                outputUri = outputUri,
                width = width,
                height = height,
                fps = recordingFps,
                bitrateMbps = recordingSettings.recordingBitrateMbps,
                sharpnessAmount = streamSharpnessShaderStrength(
                    recordingSettings.recordingSharpeningEnabled,
                    recordingSettings.recordingSharpeningAmount,
                ),
                includeMicrophone = recordingSettings.recordingMicrophoneEnabled,
                includeCamera = recordingSettings.recordingCameraEnabled,
                usesSharedMicrophone = recordingSettings.recordingMicrophoneEnabled && settings.microphoneMode != MicrophoneMode.Disabled,
                microphoneDeviceId = settings.microphoneDeviceId,
            ) { phase, error ->
                if (phase == StreamRecorderPhase.Recording && error != null) {
                    NativeInputDiagnostics.add("stream recorder notice: $error")
                } else synchronized(recordingLock) phaseUpdate@{
                    // Stop can arrive while the worker is still initializing the codecs.
                    if (phase == StreamRecorderPhase.Recording && activeRecorder == null) return@phaseUpdate
                    recordingPhase.value = phase
                    recordingError.value = error.takeIf { phase == StreamRecorderPhase.Failed || phase == StreamRecorderPhase.Interrupted }
                    if (phase == StreamRecorderPhase.Failed || phase == StreamRecorderPhase.Interrupted) {
                        NativeInputDiagnostics.add("stream recorder stopped phase=$phase error=${error.orEmpty()}")
                    }
                    if (phase == StreamRecorderPhase.Finished || phase == StreamRecorderPhase.Failed || phase == StreamRecorderPhase.Interrupted) {
                        activeRecorder = null
                        if (renderer() === activeRenderer) activeRenderer.setRecordingSink(null)
                        requestAudioUpdate()
                    }
                }
            }
        } catch (error: Exception) {
            recordingPhase.value = StreamRecorderPhase.Failed
            recordingError.value = error.message ?: error.javaClass.simpleName
            return false
        }
        activeRecorder = recorder
        if (!recorder.start()) {
            if (activeRecorder === recorder) activeRecorder = null
            return false
        }
        activeRenderer.setRecordingSink(recorder)
        requestAudioUpdate()
        return true
    }

    fun stopPersonalRecordingInBackground() = synchronized(recordingLock) {
        if (activeRecorder?.recordsPersonalInputs == true) stopStreamRecording()
    }

    fun stopStreamRecording() = synchronized(recordingLock) {
        val recorder = activeRecorder ?: return
        streamRecorderForShutdown = recorder
        activeRecorder = null
        renderer()?.setRecordingSink(null)
        requestAudioUpdate()
        recordingPhase.value = StreamRecorderPhase.Finalizing
        recorder.stop()
    }

    /** Called off Main after stop, before releasing the shared EGL context. */
    fun awaitRecordingFinished() {
        streamRecorderForShutdown?.awaitWorkerFinished()
    }

    /** Run only on the transport's serialized media dispatcher. Pass null before disposing the peer. */
    fun updateAudioSink(track: AudioTrack?) {
        val desired = track.takeIf { activeRecorder != null }
        if (recordingAudioTrack === desired) return
        val previous = recordingAudioTrack
        recordingAudioTrack = null
        runCatching { previous?.removeSink(this) }
            .onFailure { NativeInputDiagnostics.add("recording audio sink detach failed error=${it.message.orEmpty()}") }
        if (desired != null) {
            // A retiring audio track must not take down the playback scope.
            runCatching { desired.addSink(this) }
                .onSuccess { recordingAudioTrack = desired }
                .onFailure { NativeInputDiagnostics.add("recording audio sink attach failed error=${it.message.orEmpty()}") }
        }
    }
}
