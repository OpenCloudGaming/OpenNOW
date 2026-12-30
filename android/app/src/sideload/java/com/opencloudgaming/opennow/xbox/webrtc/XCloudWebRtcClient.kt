package com.opencloudgaming.opennow.xbox.webrtc

import android.content.Context
import android.media.AudioAttributes
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.opencloudgaming.opennow.InputEncoder
import com.opencloudgaming.opennow.TouchRecord
import com.opencloudgaming.opennow.xbox.XboxPlaytime
import com.opencloudgaming.opennow.StreamCaptureController
import com.opencloudgaming.opennow.StreamSettings
import com.opencloudgaming.opennow.StreamVideoSurface
import com.opencloudgaming.opennow.streamResolutionPixels
import com.opencloudgaming.opennow.xbox.api.RemoteIceCandidate
import com.opencloudgaming.opennow.xbox.api.XCloudApiClient
import com.opencloudgaming.opennow.xbox.input.ControlAndMessageChannels
import com.opencloudgaming.opennow.xbox.input.XboxKeyboard
import com.opencloudgaming.opennow.xbox.input.GamepadInputHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.webrtc.AudioTrack
import org.webrtc.DataChannel
import org.webrtc.DefaultVideoDecoderFactory
import org.webrtc.DefaultVideoEncoderFactory
import org.webrtc.EglBase
import org.webrtc.IceCandidate
import org.webrtc.MediaConstraints
import org.webrtc.MediaStream
import org.webrtc.MediaStreamTrack
import org.webrtc.PeerConnection
import org.webrtc.PeerConnectionFactory
import org.webrtc.RTCStatsReport
import org.webrtc.RtpReceiver
import org.webrtc.RtpTransceiver
import org.webrtc.SdpObserver
import org.webrtc.SessionDescription
import org.webrtc.RendererCommon
import org.webrtc.GlRectDrawer
import org.webrtc.VideoTrack
import org.webrtc.audio.JavaAudioDeviceModule
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine

data class StreamStats(
    val width: Int = 0,
    val height: Int = 0,
    val fps: Double = 0.0,
    val decodeTimeMs: Double = 0.0,
    val jitterBufMs: Double = 0.0,
    val pingMs: Double = 0.0,
    val jitterMs: Double = 0.0,
    val bitrateMbps: Double = 0.0,
    val framesDropped: Long = 0L,
    val framesDecoded: Long = 0L,
    val rollingDropPct: Double = 0.0,
    val decoderName: String = "",
)

class XCloudWebRtcClient(
    private val context: Context,
    private val api: XCloudApiClient,
    private val scope: CoroutineScope,
    private val renderer: StreamVideoSurface,
    private val inputHandler: GamepadInputHandler,
    private val settings: StreamSettings,
    private val touchSupported: Boolean = false,
    private val initialTouchEnabled: Boolean = false,
    private val rumbleEnabled: Boolean = true,
    private val isHudEnabled: () -> Boolean,
    private val onStats: (StreamStats) -> Unit,
    private val onSessionEnded: (String, Boolean, Throwable?) -> Unit,
) {
    companion object {
        private const val TAG = "XCloudWebRTC"
    }

    private val eglBase: EglBase = EglBase.create()
    private var factory: PeerConnectionFactory? = null
    private var peerConnection: PeerConnection? = null
    private var chat: DataChannel? = null
    private var channels: ControlAndMessageChannels? = null
    internal var playtime by mutableStateOf<XboxPlaytime?>(null)
        private set

    internal fun setTouchEnabled(enabled: Boolean) = channels?.setTouchEnabled(enabled)
    internal fun sendTouch(records: List<TouchRecord>) = !closed.get() && channels?.sendTouch(records) == true
    internal fun sendKeys(keys: List<InputEncoder.TextKeySpec>) = !closed.get() && channels?.sendKeys(keys) == true

    internal val keyboard = XboxKeyboard { channels?.sendKeyboardReply(it) }
    private var audioDeviceModule: JavaAudioDeviceModule? = null
    // Serialize sink changes with disposal, away from input dispatch and WebRTC callbacks.
    private val mediaDispatcher = Dispatchers.IO.limitedParallelism(1)
    private var activeVideoTrack: VideoTrack? = null
    private var activeAudioTrack: AudioTrack? = null
    internal val capture = StreamCaptureController(
        context.applicationContext, eglBase, renderer = { renderer }, sourceSettings = { settings },
        requestAudioUpdate = ::requestRecordingAudioUpdate,
    )

    private var host: String = ""
    private var gsToken: String = ""
    private var sessionPath: String = ""
    private val iceSent = AtomicBoolean(false)
    private val sdpReady = AtomicBoolean(false)
    private val wasConnected = AtomicBoolean(false)
    private val pendingLocalCandidates = java.util.concurrent.CopyOnWriteArrayList<IceCandidate>()
    private val closed = AtomicBoolean(false)

    /** "H.264", "H.265", "AV1"… once the answer has been read; empty before that. */
    @Volatile
    var videoCodec: String = ""

    // Delta tracking for real-time per-window DT, jitter buffer, drops, and bitrate
    private var prevDecodeTimeSec = 0.0
    private var prevFramesDecoded = 0L
    private var prevFramesDropped = 0L
    private var prevJitterBufDelaySec = 0.0
    private var prevJitterBufEmitted = 0L
    private var prevBytesReceived = 0L
    private var prevStatsTsMs = 0L

    fun initRenderer(onFirstFrame: () -> Unit) {
        renderer.init(eglBase.eglBaseContext, object : RendererCommon.RendererEvents {
            override fun onFirstFrameRendered() = onFirstFrame()
            override fun onFrameResolutionChanged(width: Int, height: Int, rotation: Int) = Unit
        }, EglBase.CONFIG_PLAIN, GlRectDrawer())
        // StreamVideoSurface controls the video bounds and the EGL crop for each layout.
        renderer.setEnableHardwareScaler(false)
        renderer.setMirror(false)
        renderer.setScalingType(RendererCommon.ScalingType.SCALE_ASPECT_FIT)
    }

    suspend fun connect(host: String, gsToken: String, sessionPath: String) {
        this.host = host
        this.gsToken = gsToken
        this.sessionPath = sessionPath
        com.opencloudgaming.opennow.WebRtcRuntime.ensureInitialized(context)

        val audioAttrs = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_GAME)
            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
            .build()

        // The audio module opens an AudioRecord, which needs RECORD_AUDIO at runtime. If the user
        // denied it (or the device refuses), carry on video-only instead of dying.
        val adm = runCatching {
            JavaAudioDeviceModule.builder(context.applicationContext)
                .setAudioAttributes(audioAttrs)
                .setUseLowLatency(true)
                .setUseStereoInput(false)
                .setUseStereoOutput(true)
                .createAudioDeviceModule()
        }.getOrNull()
        audioDeviceModule = adm

        val decoderFactory = DefaultVideoDecoderFactory(eglBase.eglBaseContext)
        val encoderFactory = DefaultVideoEncoderFactory(eglBase.eglBaseContext, true, true)

        val pcfBuilder = PeerConnectionFactory.builder()
        if (adm != null) pcfBuilder.setAudioDeviceModule(adm)
        val pcf = pcfBuilder
            .setVideoDecoderFactory(decoderFactory)
            .setVideoEncoderFactory(encoderFactory)
            .createPeerConnectionFactory()
        factory = pcf

        val rtcConfig = PeerConnection.RTCConfiguration(emptyList()).apply {
            sdpSemantics = PeerConnection.SdpSemantics.UNIFIED_PLAN
            bundlePolicy = PeerConnection.BundlePolicy.MAXBUNDLE
            rtcpMuxPolicy = PeerConnection.RtcpMuxPolicy.REQUIRE
            continualGatheringPolicy = PeerConnection.ContinualGatheringPolicy.GATHER_ONCE
        }

        val pc = pcf.createPeerConnection(rtcConfig, peerObserver)
            ?: throw IllegalStateException("Failed to create PeerConnection")
        peerConnection = pc

        // Unified Plan: declare receive-only video & audio transceivers before offer
        pc.addTransceiver(
            MediaStreamTrack.MediaType.MEDIA_TYPE_VIDEO,
            RtpTransceiver.RtpTransceiverInit(RtpTransceiver.RtpTransceiverDirection.RECV_ONLY),
        )
        pc.addTransceiver(
            MediaStreamTrack.MediaType.MEDIA_TYPE_AUDIO,
            RtpTransceiver.RtpTransceiverInit(RtpTransceiver.RtpTransceiverDirection.RECV_ONLY),
        )

        // Create xCloud's 4 DataChannels with their required subprotocols
        val (width, height) = streamResolutionPixels(settings)
        val chCoordinator = ControlAndMessageChannels(
            width = width,
            height = height,
            inputHandler = inputHandler,
            touchSupported = touchSupported,
            initialTouchEnabled = initialTouchEnabled,
            onPlaytime = { time ->
                scope.launch(Dispatchers.Main) {
                    if (!closed.get()) playtime = time.takeIf { it.seconds >= 0 }
                }
            },
            onKeyboard = { id, content ->
                scope.launch(Dispatchers.Main) {
                    if (!closed.get()) keyboard.receive(id, content)
                }
            },
            analogMinIntervalMs = 8L,
            rumbleEnabled = rumbleEnabled,
        )
        channels = chCoordinator

        chat = pc.createDataChannel("chat", DataChannel.Init().apply {
            ordered = true
            protocol = "chatV1"
        })
        pc.createDataChannel("control", DataChannel.Init().apply {
            ordered = true
            protocol = "controlV1"
        })?.let { chCoordinator.attachControlChannel(it) }
        pc.createDataChannel("input", DataChannel.Init().apply {
            ordered = true
            protocol = "1.0"
        })?.let { chCoordinator.attachInputChannel(it) }
        pc.createDataChannel("message", DataChannel.Init().apply {
            ordered = true
            protocol = "messageV1"
        })?.let { chCoordinator.attachMessageChannel(it) }

        val offer = createOfferSuspend(pc)
        val mungedOffer = SdpMunger.preferH264AndSetBitrate(offer.description, settings.maxBitrateMbps * 1000)
        setLocalDescriptionSuspend(pc, SessionDescription(SessionDescription.Type.OFFER, mungedOffer))

        val remoteAnswerSdp = api.exchangeSdp(host, gsToken, sessionPath, mungedOffer)
        videoCodec = VideoCodec.fromSdp(remoteAnswerSdp)
        setRemoteDescriptionSuspend(pc, SessionDescription(SessionDescription.Type.ANSWER, remoteAnswerSdp))
        sdpReady.set(true)

        // Flush first buffered ICE candidate now that SDP answer is applied
        pendingLocalCandidates.firstOrNull()?.let { sendIceCandidateOnce(it) }

        startStatsLoop()
        startKeepaliveLoop()
    }

    fun requestKeyframe() {
        channels?.requestKeyframe()
    }

    fun setAudioMuted(muted: Boolean) {
        if (!closed.get()) audioDeviceModule?.setSpeakerMute(muted)
    }

    fun sendXboxGuideTap() {
        channels?.sendXboxGuideTap()
    }

    private fun requestRecordingAudioUpdate() {
        if (closed.get()) return
        scope.launch(mediaDispatcher) {
            if (!closed.get()) capture.updateAudioSink(activeAudioTrack)
        }
    }

    private fun attachRemoteTrack(track: MediaStreamTrack?) {
        if (track == null || closed.get()) return
        scope.launch(mediaDispatcher) {
            if (closed.get()) return@launch
            when (track) {
                is VideoTrack -> if (activeVideoTrack == null) {
                    activeVideoTrack = track
                    track.setEnabled(true)
                    track.addSink(renderer)
                }
                is AudioTrack -> {
                    activeAudioTrack = track
                    capture.updateAudioSink(track)
                }
            }
        }
    }

    suspend fun close() {
        if (!closed.compareAndSet(false, true)) return
        renderer.prepareForRelease()
        capture.stopStreamRecording()
        withContext(NonCancellable + mediaDispatcher) {
            runCatching { channels?.close() }
            runCatching { chat?.dispose() }
            runCatching { activeVideoTrack?.removeSink(renderer) }
            activeVideoTrack = null
            capture.updateAudioSink(null)
            activeAudioTrack = null
            capture.awaitRecordingFinished()
            runCatching { peerConnection?.close() }
            runCatching { peerConnection?.dispose() }
            peerConnection = null
            // The audio module belongs to the factory: releasing it after the factory has been disposed
            // is a native release of a dead object, which kills the process without a Java exception.
            runCatching { audioDeviceModule?.release() }
            audioDeviceModule = null
            runCatching { factory?.dispose() }
            factory = null
            runCatching { renderer.release() }
            runCatching { eglBase.release() }
        }
    }

    private val peerObserver = object : PeerConnection.Observer {
        override fun onIceCandidate(candidate: IceCandidate) {
            if (closed.get()) return
            pendingLocalCandidates.add(candidate)
            if (sdpReady.get()) {
                sendIceCandidateOnce(candidate)
            }
        }

        override fun onIceCandidatesRemoved(candidates: Array<out IceCandidate>?) = Unit

        override fun onConnectionChange(newState: PeerConnection.PeerConnectionState) {
            Log.i(TAG, "PeerConnection state: $newState")
            when (newState) {
                PeerConnection.PeerConnectionState.CONNECTED -> {
                    wasConnected.set(true)
                }
                PeerConnection.PeerConnectionState.CLOSED,
                PeerConnection.PeerConnectionState.DISCONNECTED,
                -> if (!closed.get()) {
                    val graceful = wasConnected.get()
                    onSessionEnded("webrtc_${newState.name.lowercase()}", graceful, null)
                }
                PeerConnection.PeerConnectionState.FAILED -> if (!closed.get()) {
                    onSessionEnded("webrtc_failed", false, null)
                }
                else -> Unit
            }
        }

        override fun onTrack(transceiver: RtpTransceiver?) {
            attachRemoteTrack(transceiver?.receiver?.track())
        }

        override fun onAddTrack(receiver: RtpReceiver?, streams: Array<out MediaStream>?) {
            attachRemoteTrack(receiver?.track())
        }

        override fun onSignalingChange(state: PeerConnection.SignalingState?) = Unit
        override fun onIceConnectionChange(state: PeerConnection.IceConnectionState?) = Unit
        override fun onIceConnectionReceivingChange(receiving: Boolean) = Unit
        override fun onIceGatheringChange(state: PeerConnection.IceGatheringState?) = Unit
        override fun onAddStream(stream: MediaStream?) = Unit
        override fun onRemoveStream(stream: MediaStream?) = Unit
        override fun onDataChannel(dc: DataChannel?) = Unit
        override fun onRenegotiationNeeded() = Unit
    }

    private fun sendIceCandidateOnce(candidate: IceCandidate) {
        if (!iceSent.compareAndSet(false, true)) return
        scope.launch(Dispatchers.Main) {
            runCatching {
                val remotes = api.exchangeIce(
                    host = host,
                    gsToken = gsToken,
                    sessionPath = sessionPath,
                    candidate = candidate.sdp,
                    sdpMid = candidate.sdpMid ?: "0",
                    sdpMLineIndex = candidate.sdpMLineIndex,
                )
                addRemoteCandidates(remotes)
            }.onFailure { err ->
                if (closed.get()) return@onFailure
                onSessionEnded("ice_exchange", false, err)
            }
        }
    }

    private fun addRemoteCandidates(remotes: List<RemoteIceCandidate>) {
        val pc = peerConnection ?: return
        for (c in remotes) {
            val sdp = c.candidate.removePrefix("a=")
            pc.addIceCandidate(IceCandidate(c.sdpMid, c.sdpMLineIndex, sdp))
        }
        Log.i(TAG, "Added ${remotes.size} remote ICE candidates")
    }

    private fun startStatsLoop() {
        scope.launch(Dispatchers.Main) {
            while (!closed.get()) {
                delay(2000L)
                if (!isHudEnabled()) continue
                val pc = peerConnection ?: break
                pc.getStats { report -> parseStatsReport(report) }
            }
        }
    }

    private fun startKeepaliveLoop() {
        scope.launch(Dispatchers.IO) {
            while (!closed.get()) {
                delay(55_000L)
                if (!closed.get()) {
                    api.sendKeepalive(host, gsToken, sessionPath)
                }
            }
        }
    }

    private fun parseStatsReport(report: RTCStatsReport) {
        var width = 0
        var height = 0
        var fps = 0.0
        var totalDecodeSec = 0.0
        var framesDecoded = 0L
        var framesDropped = 0L
        var jitterBufDelaySec = 0.0
        var jitterBufEmitted = 0L
        var bytesReceived = 0L
        var jitterMs = 0.0
        var pingMs = 0.0
        var decoderImpl = ""

        for (stat in report.statsMap.values) {
            val m = stat.members
            if (stat.type == "inbound-rtp" && m["kind"] == "video") {
                width = (m["frameWidth"] as? Number)?.toInt() ?: 0
                height = (m["frameHeight"] as? Number)?.toInt() ?: 0
                fps = (m["framesPerSecond"] as? Number)?.toDouble() ?: 0.0
                totalDecodeSec = (m["totalDecodeTime"] as? Number)?.toDouble() ?: 0.0
                framesDecoded = (m["framesDecoded"] as? Number)?.toLong() ?: 0L
                framesDropped = (m["framesDropped"] as? Number)?.toLong() ?: 0L
                jitterBufDelaySec = (m["jitterBufferDelay"] as? Number)?.toDouble() ?: 0.0
                jitterBufEmitted = (m["jitterBufferEmittedCount"] as? Number)?.toLong() ?: 0L
                bytesReceived = (m["bytesReceived"] as? Number)?.toLong() ?: 0L
                jitterMs = ((m["jitter"] as? Number)?.toDouble() ?: 0.0) * 1000.0
                decoderImpl = (m["decoderImplementation"] as? String).orEmpty()
            } else if (stat.type == "candidate-pair" && m["nominated"] == true) {
                val rttSec = (m["currentRoundTripTime"] as? Number)?.toDouble() ?: 0.0
                if (rttSec > 0.0) pingMs = rttSec * 1000.0
            }
        }

        val now = System.currentTimeMillis()
        val deltaFrames = (framesDecoded - prevFramesDecoded).coerceAtLeast(0L)
        val deltaDropped = (framesDropped - prevFramesDropped).coerceAtLeast(0L)
        val deltaTotal = deltaFrames + deltaDropped
        val rollingDropPct = if (deltaTotal > 0L) (deltaDropped * 100.0 / deltaTotal) else 0.0

        val deltaDecodeSec = (totalDecodeSec - prevDecodeTimeSec).coerceAtLeast(0.0)
        val dtMs = if (deltaFrames > 0) {
            (deltaDecodeSec / deltaFrames) * 1000.0
        } else if (framesDecoded > 0) {
            (totalDecodeSec / framesDecoded) * 1000.0
        } else {
            0.0
        }

        val deltaJbCount = (jitterBufEmitted - prevJitterBufEmitted).coerceAtLeast(0L)
        val deltaJbSec = (jitterBufDelaySec - prevJitterBufDelaySec).coerceAtLeast(0.0)
        val jbMs = if (deltaJbCount > 0) {
            (deltaJbSec / deltaJbCount) * 1000.0
        } else if (jitterBufEmitted > 0) {
            (jitterBufDelaySec / jitterBufEmitted) * 1000.0
        } else {
            0.0
        }

        val bitrateMbps = if (prevStatsTsMs > 0 && now > prevStatsTsMs) {
            val deltaBytes = (bytesReceived - prevBytesReceived).coerceAtLeast(0L)
            (deltaBytes * 8.0) / ((now - prevStatsTsMs) * 1000.0)
        } else {
            0.0
        }

        prevFramesDecoded = framesDecoded
        prevFramesDropped = framesDropped
        prevDecodeTimeSec = totalDecodeSec
        prevJitterBufEmitted = jitterBufEmitted
        prevJitterBufDelaySec = jitterBufDelaySec
        prevBytesReceived = bytesReceived
        prevStatsTsMs = now

        val codecLabel = decoderImpl
        onStats(
            StreamStats(
                width = width,
                height = height,
                fps = fps,
                decodeTimeMs = dtMs,
                jitterBufMs = jbMs,
                pingMs = pingMs,
                jitterMs = jitterMs,
                bitrateMbps = bitrateMbps,
                framesDropped = framesDropped,
                framesDecoded = framesDecoded,
                rollingDropPct = rollingDropPct,
                decoderName = codecLabel,
            ),
        )
    }

    private suspend fun createOfferSuspend(pc: PeerConnection): SessionDescription =
        suspendCancellableCoroutine { cont ->
            val constraints = MediaConstraints().apply {
                mandatory.add(MediaConstraints.KeyValuePair("OfferToReceiveAudio", "true"))
                mandatory.add(MediaConstraints.KeyValuePair("OfferToReceiveVideo", "true"))
            }
            pc.createOffer(
                object : SimpleSdpObserver() {
                    override fun onCreateSuccess(sdp: SessionDescription) = cont.resume(sdp)
                    override fun onCreateFailure(err: String?) = cont.resumeWithException(RuntimeException("createOffer: $err"))
                },
                constraints,
            )
        }

    private suspend fun setLocalDescriptionSuspend(pc: PeerConnection, sdp: SessionDescription) =
        suspendCancellableCoroutine<Unit> { cont ->
            pc.setLocalDescription(
                object : SimpleSdpObserver() {
                    override fun onSetSuccess() = cont.resume(Unit)
                    override fun onSetFailure(err: String?) = cont.resumeWithException(RuntimeException("setLocalDescription: $err"))
                },
                sdp,
            )
        }

    private suspend fun setRemoteDescriptionSuspend(pc: PeerConnection, sdp: SessionDescription) =
        suspendCancellableCoroutine<Unit> { cont ->
            pc.setRemoteDescription(
                object : SimpleSdpObserver() {
                    override fun onSetSuccess() = cont.resume(Unit)
                    override fun onSetFailure(err: String?) = cont.resumeWithException(RuntimeException("setRemoteDescription: $err"))
                },
                sdp,
            )
        }

    private open class SimpleSdpObserver : SdpObserver {
        override fun onCreateSuccess(sdp: SessionDescription) = Unit
        override fun onSetSuccess() = Unit
        override fun onCreateFailure(err: String?) = Unit
        override fun onSetFailure(err: String?) = Unit
    }
}
