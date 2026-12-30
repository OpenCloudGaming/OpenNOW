package com.opencloudgaming.opennow.xbox.input

import android.os.Process
import android.os.SystemClock
import android.util.Log
import com.opencloudgaming.opennow.InputEncoder
import com.opencloudgaming.opennow.MAX_CONCURRENT_TOUCHES
import com.opencloudgaming.opennow.TouchPhase
import com.opencloudgaming.opennow.TouchRecord
import com.opencloudgaming.opennow.xbox.XboxPlaytime
import org.json.JSONArray
import org.json.JSONObject
import org.webrtc.DataChannel
import java.nio.ByteBuffer
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

/**
 * Coordinates xCloud's `message`, `control`, and `input` WebRTC DataChannels:
 * 1. Sends `messageV1` Handshake on `message` channel open.
 * 2. On `HandshakeAck`, authorizes `control`, announces gamepad 0, sends screen dimensions,
 *    and enables event-driven binary `input` dispatch (0ms delay on button presses, 8ms coalesce
 *    on analog stick moves, 500ms keepalive when idle).
 */
internal class ControlAndMessageChannels(
    private val width: Int,
    private val height: Int,
    private val inputHandler: GamepadInputHandler,
    private val touchSupported: Boolean,
    initialTouchEnabled: Boolean,
    private val onPlaytime: (XboxPlaytime) -> Unit,
    private val onKeyboard: (String, String?) -> Unit,
    private val analogMinIntervalMs: Long = 8L, // max 125 Hz analog sends, 0ms delay on buttons
    private val rumbleEnabled: Boolean = true,
) {
    companion object {
        private const val TAG = "XCloudChannels"
        private const val CONTROL_ACCESS_KEY = "4BDB3609-C1F1-4195-9B37-FEFF45DA8B8E"
        private const val KEEPALIVE_INTERVAL_MS = 500L
    }

    private var messageChannel: DataChannel? = null
    private var controlChannel: DataChannel? = null
    private var inputChannel: DataChannel? = null

    private val sequence = AtomicInteger(0)
    private val rumbleController by lazy { GamepadRumbleController() }
    private val scheduler = Executors.newSingleThreadScheduledExecutor { r ->
        Thread({
            runCatching { Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_DISPLAY) }
            r.run()
        }, "xcloud-input-tx")
    }
    private var keepaliveFuture: ScheduledFuture<*>? = null
    private val analogFlushScheduled = AtomicBoolean(false)
    @Volatile
    private var lastSendElapsedMs = 0L
    @Volatile
    private var handshakeDone = false
    @Volatile
    private var inputStarted = false

    @Volatile private var touchEnabled = initialTouchEnabled
    @Volatile private var serverDimensions = width to height
    // Never hold this lock while sending to WebRTC. UI input only waits for queue bookkeeping.
    private val enqueueLock = Any()
    private val contacts = arrayOfNulls<TouchRecord>(MAX_CONCURRENT_TOUCHES)
    private var pendingMove: AtomicReference<List<TouchRecord>?>? = null

    fun attachMessageChannel(dc: DataChannel) {
        messageChannel = dc
        dc.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) = Unit
            override fun onStateChange() {
                if (dc.state() == DataChannel.State.OPEN) {
                    sendHandshake()
                }
            }

            override fun onMessage(buffer: DataChannel.Buffer) {
                val bytes = ByteArray(buffer.data.remaining())
                buffer.data.get(bytes)
                val text = String(bytes, Charsets.UTF_8)
                handleMessageJson(text)
            }
        })
    }

    fun attachControlChannel(dc: DataChannel) {
        controlChannel = dc
        dc.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) = Unit
            override fun onStateChange() {
                if (dc.state() == DataChannel.State.OPEN && handshakeDone) {
                    authorizeControlAndGamepad()
                }
            }

            override fun onMessage(buffer: DataChannel.Buffer) = Unit
        })
    }

    fun attachInputChannel(dc: DataChannel) {
        inputChannel = dc
        dc.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) = Unit
            override fun onStateChange() {
                if (dc.state() == DataChannel.State.OPEN && handshakeDone) {
                    startInputLoop()
                }
            }

            override fun onMessage(buffer: DataChannel.Buffer) {
                if (!buffer.binary) return
                val bytes = ByteArray(buffer.data.remaining())
                buffer.data.get(bytes)
                InputPacketSerializer.parseServerDimensions(bytes)?.let { serverDimensions = it }
                val vib = InputPacketSerializer.parseVibrationPacket(bytes)
                if (vib != null && rumbleEnabled) {
                    rumbleController.handleVibration(vib)
                }
            }
        })
    }

    fun setTouchEnabled(enabled: Boolean) = synchronized(enqueueLock) {
        if (!touchSupported || enabled == touchEnabled || scheduler.isShutdown) return
        touchEnabled = enabled
        if (handshakeDone) scheduler.execute { synchronized(this) { sendTouchConfig() } }
    }

    private fun sendTouchConfig() {
        if (scheduler.isShutdown) return
        sendText(messageChannel, generateMessage(
            "/streaming/characteristics/touchinputenabledchanged",
            JSONObject().put("touchInputEnabled", touchEnabled),
        ))
    }

    fun sendTouch(records: List<TouchRecord>): Boolean = synchronized(enqueueLock) {
        if (!touchEnabled || !inputStarted || scheduler.isShutdown || records.isEmpty()) return false
        // Bound the move backlog. A press or release must follow the last sample for the old slots.
        if (records.first().phase == TouchPhase.MOVE) {
            val previous = pendingMove
            if (previous != null && previous.getAndUpdate { if (it != null) records else null } != null) return true
            val batch = AtomicReference<List<TouchRecord>?>(records)
            pendingMove = batch
            scheduler.execute { batch.getAndSet(null)?.let(::transmitTouch) }
        } else {
            pendingMove = null
            scheduler.execute { transmitTouch(records) }
        }
        return true
    }

    private fun transmitTouch(records: List<TouchRecord>) = transmit { sequence, timestamp ->
        val (w, h) = serverDimensions
        InputPacketSerializer.buildPointerPacket(sequence, timestamp, records, w, h, contacts)
    }

    fun sendKeys(keys: List<InputEncoder.TextKeySpec>): Boolean = synchronized(enqueueLock) {
        if (!inputStarted || scheduler.isShutdown) return false
        scheduler.execute {
            for (batch in keys.chunked(32)) {
                transmit { sequence, timestamp -> InputPacketSerializer.buildKeyboardPacket(sequence, timestamp, batch) }
            }
        }
        return true
    }

    fun sendKeyboardReply(reply: String) = sendText(messageChannel, reply)

    fun requestKeyframe() {
        val payload = JSONObject().apply {
            put("message", "videoKeyframeRequested")
            put("ifrRequested", true)
        }
        sendText(controlChannel, payload.toString())
    }

    /**
     * Sends a brief Xbox Guide (Nexus) button tap so users can open the native Xbox Guide
     * to save or quit cleanly inside the game even on remotes/pads without a Nexus button.
     */
    fun sendXboxGuideTap() {
        if (!inputStarted) return
        scheduler.execute {
            val base = inputHandler.snapshot()
            transmitFrame(base.copy(nexus = true))
        }
        scheduler.schedule({
            transmitFrame(inputHandler.snapshot().copy(nexus = false))
        }, 120L, TimeUnit.MILLISECONDS)
    }

    @Synchronized
    fun close() {
        listOfNotNull(messageChannel, controlChannel, inputChannel).forEach { channel ->
            runCatching { channel.unregisterObserver() }
        }
        inputHandler.setStateChangeListener(null)
        keepaliveFuture?.cancel(true)
        rumbleController.close()
        synchronized(enqueueLock) {
            inputStarted = false
            pendingMove = null
            scheduler.shutdownNow()
        }
        // The peer owns the native transport. Drop the Java references after dispatch stops.
        listOfNotNull(messageChannel, controlChannel, inputChannel).forEach { channel ->
            runCatching { channel.dispose() }
        }
        messageChannel = null
        controlChannel = null
        inputChannel = null
    }

    private fun sendHandshake() {
        val handshake = JSONObject().apply {
            put("type", "Handshake")
            put("version", "messageV1")
            put("id", UUID.randomUUID().toString())
            put("cv", "0")
        }
        Log.i(TAG, "Sending messageV1 Handshake")
        sendText(messageChannel, handshake.toString())
    }

    private fun handleMessageJson(raw: String) {
        runCatching<Unit> {
            val json = JSONObject(raw)
            when (json.optString("type")) {
                "HandshakeAck" -> {
                    Log.i(TAG, "Received HandshakeAck — activating control & input channels")
                    handshakeDone = true
                    authorizeControlAndGamepad()
                    sendSystemConfig()
                    startInputLoop()
                }
                "SenderCancel" -> onKeyboard(json.optString("id"), null)
                "TransactionStart", "Message" -> {
                    when (json.optString("target")) {
                        "/streaming/systemUi/messages/ShowVirtualKeyboard" ->
                            onKeyboard(json.optString("id"), json.optString("content", "{}"))
                        "/streaming/systemUi/messages/ShowGameTimeNotification" ->
                            XboxPlaytime.parse(json.optString("content"), SystemClock.elapsedRealtime())?.let(onPlaytime)
                    }
                }
                else -> Log.d(TAG, "Message channel: ${json.optString("type")} ${json.optString("target")}")
            }
        }.onFailure { Log.w(TAG, "Invalid message channel JSON") }
    }

    private fun authorizeControlAndGamepad() {
        val dc = controlChannel ?: return
        if (dc.state() != DataChannel.State.OPEN) return

        sendText(
            dc,
            JSONObject().apply {
                put("message", "authorizationRequest")
                put("accessKey", CONTROL_ACCESS_KEY)
            }.toString(),
        )
        sendText(
            dc,
            JSONObject().apply {
                put("message", "gamepadChanged")
                put("gamepadIndex", 0)
                put("wasAdded", true)
            }.toString(),
        )
        // Request a single initial keyframe on connect (avoiding periodic I-frame spikes every 5s)
        requestKeyframe()
    }

    private fun sendSystemConfig() {
        val dc = messageChannel ?: return
        sendText(
            dc,
            generateMessage(
                "/streaming/systemUi/configuration",
                JSONObject().apply {
                    put("version", JSONArray().put(0).put(2).put(0))
                    put("systemUis", JSONArray().put(10).put(42)) // ShowVirtualKeyboard, ShowGameTimeNotification
                },
            ),
        )
        sendText(
            dc,
            generateMessage(
                "/streaming/properties/clientappinstallidchanged",
                JSONObject().put("clientAppInstallId", UUID.randomUUID().toString()),
            ),
        )
        sendText(
            dc,
            generateMessage(
                "/streaming/characteristics/orientationchanged",
                JSONObject().put("orientation", 0),
            ),
        )
        sendTouchConfig()
        sendText(
            dc,
            generateMessage(
                "/streaming/characteristics/clientdevicecapabilities",
                JSONObject(),
            ),
        )
        sendText(
            dc,
            generateMessage(
                "/streaming/characteristics/dimensionschanged",
                JSONObject().apply {
                    put("horizontal", width)
                    put("vertical", height)
                    put("preferredWidth", width)
                    put("preferredHeight", height)
                    put("safeAreaLeft", 0)
                    put("safeAreaTop", 0)
                    put("safeAreaRight", width)
                    put("safeAreaBottom", height)
                    put("supportsCustomResolution", true)
                },
            ),
        )
    }

    private fun startInputLoop() {
        if (inputStarted) return
        val dc = inputChannel ?: return
        if (dc.state() != DataChannel.State.OPEN) return
        // 1. Send ClientMetadata packet first
        val metaBytes = InputPacketSerializer.buildClientMetadataPacket(
            sequence = sequence.incrementAndGet(),
            timestampMs = inputHandler.uptimeMs(),
            maxTouchpoints = if (touchSupported) MAX_CONCURRENT_TOUCHES else 0,
        )
        sendBinary(dc, metaBytes)
        inputStarted = true
        Log.i(TAG, "Sent input ClientMetadata — event-driven gamepad dispatch active (0ms button / ${analogMinIntervalMs}ms analog)")

        // 2. Event-driven immediate dispatch (0ms latency on button presses, 8ms coalesce on stick moves)
        inputHandler.setStateChangeListener { frame, immediate ->
            if (immediate) {
                scheduler.execute { transmitFrame(frame) }
            } else {
                val elapsed = SystemClock.elapsedRealtime() - lastSendElapsedMs
                if (elapsed >= analogMinIntervalMs) {
                    scheduler.execute { transmitFrame(inputHandler.snapshot()) }
                } else if (analogFlushScheduled.compareAndSet(false, true)) {
                    val delay = (analogMinIntervalMs - elapsed).coerceAtLeast(1L)
                    scheduler.schedule({
                        analogFlushScheduled.set(false)
                        transmitFrame(inputHandler.snapshot())
                    }, delay, TimeUnit.MILLISECONDS)
                }
            }
        }

        // 3. Low-overhead keepalive only when idle
        keepaliveFuture = scheduler.scheduleAtFixedRate({
            val idleMs = SystemClock.elapsedRealtime() - lastSendElapsedMs
            if (idleMs >= KEEPALIVE_INTERVAL_MS) {
                transmitFrame(inputHandler.snapshot())
            }
        }, KEEPALIVE_INTERVAL_MS, KEEPALIVE_INTERVAL_MS, TimeUnit.MILLISECONDS)
    }

    private fun transmitFrame(frame: GamepadFrame) = transmit { sequence, timestamp ->
        InputPacketSerializer.buildGamepadPacket(sequence, timestamp, frame)
    }

    private inline fun transmit(packet: (Int, Double) -> ByteArray) = synchronized(this) {
        if (scheduler.isShutdown) return
        val ch = inputChannel ?: return
        if (ch.state() != DataChannel.State.OPEN) return
        lastSendElapsedMs = SystemClock.elapsedRealtime()
        sendBinary(ch, packet(sequence.incrementAndGet(), inputHandler.uptimeMs()))
    }

    private fun generateMessage(target: String, content: JSONObject): String {
        return JSONObject().apply {
            put("type", "Message")
            put("content", content.toString())
            put("id", UUID.randomUUID().toString())
            put("target", target)
            put("cv", "")
        }.toString()
    }

    private fun sendText(dc: DataChannel?, text: String) {
        if (dc == null || dc.state() != DataChannel.State.OPEN) return
        dc.send(DataChannel.Buffer(ByteBuffer.wrap(text.toByteArray(Charsets.UTF_8)), false))
    }

    private fun sendBinary(dc: DataChannel?, bytes: ByteArray) {
        if (dc == null || dc.state() != DataChannel.State.OPEN) return
        dc.send(DataChannel.Buffer(ByteBuffer.wrap(bytes), true))
    }
}
