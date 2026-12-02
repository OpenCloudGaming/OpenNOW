package com.opencloudgaming.opennow

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaFormat
import android.os.SystemClock
import java.nio.ByteBuffer
import java.nio.ByteOrder

private const val NVST_AUDIO_PENDING_LIMIT_BYTES = 19_200
private const val NVST_AUDIO_DIAGNOSTIC_INTERVAL_MS = 5_000L

/** Android's Opus decoder; partial writes retain PCM within a bounded 100 ms queue. */
internal class NvstAudioOutput(
    private val lowLatencyGameAudio: Boolean,
    private val recordingAudio: (ByteBuffer) -> Unit,
) {
    private val codec = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS)
    private val track: AudioTrack
    private val info = MediaCodec.BufferInfo()
    private val pending = java.util.ArrayDeque<ByteBuffer>()
    private var pendingBytes = 0
    private var peakPendingBytes = 0
    private var droppedPcmBytes = 0L
    private var droppedOpusPackets = 0L
    private var lastPressureLoggedAtMs = -NVST_AUDIO_DIAGNOSTIC_INTERVAL_MS
    private var appliedMute: Boolean? = null

    init {
        var openedTrack: AudioTrack? = null
        try {
            val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_OPUS, 48000, 2)
            val head = ByteBuffer.allocate(19).order(ByteOrder.LITTLE_ENDIAN)
                .put("OpusHead".toByteArray(Charsets.US_ASCII)).put(1).put(2).putShort(0).putInt(48000).putShort(0).put(0)
            format.setByteBuffer("csd-0", ByteBuffer.wrap(head.array()))
            format.setByteBuffer("csd-1", ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(0).apply { flip() })
            format.setByteBuffer("csd-2", ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(80_000_000).apply { flip() })
            codec.configure(format, null, null, 0)
            codec.start()
            openedTrack = AudioTrack.Builder()
                .setAudioAttributes(AudioAttributes.Builder().setUsage(streamAudioUsage(lowLatencyGameAudio)).setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).build())
                .setAudioFormat(AudioFormat.Builder().setSampleRate(48000).setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).setEncoding(AudioFormat.ENCODING_PCM_16BIT).build())
                .setBufferSizeInBytes(maxOf(3840, AudioTrack.getMinBufferSize(48000, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT)))
                .setTransferMode(AudioTrack.MODE_STREAM)
                .apply {
                    if (shouldUseLowLatencyStreamAudio(android.os.Build.VERSION.SDK_INT, lowLatencyGameAudio)) {
                        setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
                    }
                }
                .build()
            check(openedTrack.state == AudioTrack.STATE_INITIALIZED) { "NVST audio output unavailable" }
            openedTrack.play()
            track = openedTrack
        } catch (error: Exception) {
            openedTrack?.release()
            codec.release()
            throw error
        }
    }

    fun feed(bytes: ByteBuffer, ptsUs: Long, muted: Boolean) {
        if (appliedMute != muted) {
            if (track.setVolume(if (muted) 0f else 1f) == AudioTrack.SUCCESS) appliedMute = muted
        }
        drain()
        // This dedicated audio worker can wait briefly without holding up video or input.
        val index = codec.dequeueInputBuffer(5_000)
        if (index >= 0) {
            val size = bytes.remaining()
            codec.getInputBuffer(index)!!.apply { clear(); put(bytes) }
            codec.queueInputBuffer(index, 0, size, ptsUs, 0)
        } else {
            droppedOpusPackets++
            recordPressure("decoder-input-unavailable")
        }
        drain()
    }

    fun drain() {
        drainPcm()
        repeat(8) {
            val output = codec.dequeueOutputBuffer(info, 0)
            if (output == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED || output == MediaCodec.INFO_OUTPUT_BUFFERS_CHANGED) return@repeat
            if (output < 0) return
            try {
                codec.getOutputBuffer(output)?.let { pcm ->
                    pcm.position(info.offset)
                    pcm.limit(info.offset + info.size)
                    if (pcm.hasRemaining()) {
                        runCatching {
                            recordingAudio(pcm.duplicate().apply {
                                position(info.offset)
                                limit(info.offset + info.size)
                            })
                        }
                    }
                    if (pending.isEmpty()) writePcm(pcm)
                    if (pcm.hasRemaining()) {
                        // A stalled output cannot retain unbounded audio or block the video worker.
                        val previousDroppedBytes = droppedPcmBytes
                        while (pending.isNotEmpty() && pendingBytes + pcm.remaining() > NVST_AUDIO_PENDING_LIMIT_BYTES) {
                            val droppedBytes = pending.removeFirst().remaining()
                            pendingBytes -= droppedBytes
                            droppedPcmBytes += droppedBytes
                        }
                        if (pcm.remaining() <= NVST_AUDIO_PENDING_LIMIT_BYTES) {
                            val retained = ByteBuffer.allocateDirect(pcm.remaining()).apply { put(pcm); flip() }
                            pendingBytes += retained.remaining()
                            peakPendingBytes = maxOf(peakPendingBytes, pendingBytes)
                            pending.addLast(retained)
                        } else {
                            droppedPcmBytes += pcm.remaining()
                        }
                        if (droppedPcmBytes != previousDroppedBytes) {
                            recordPressure("pcm-queue-overflow")
                        }
                    }
                }
            } finally { codec.releaseOutputBuffer(output, false) }
        }
    }

    private fun drainPcm() {
        while (pending.isNotEmpty()) {
            val pcm = pending.first()
            val written = writePcm(pcm)
            if (written <= 0) return
            pendingBytes -= written
            if (pcm.hasRemaining()) return
            pending.removeFirst()
        }
    }

    private fun writePcm(pcm: ByteBuffer): Int =
        track.write(pcm, pcm.remaining(), AudioTrack.WRITE_NON_BLOCKING).also {
            check(it >= 0) { "NVST audio output write failed: $it" }
        }

    private fun recordPressure(event: String) {
        val now = SystemClock.elapsedRealtime()
        if (now - lastPressureLoggedAtMs < NVST_AUDIO_DIAGNOSTIC_INTERVAL_MS) return
        lastPressureLoggedAtMs = now
        NativeInputDiagnostics.retain("nvst.audio-pressure", diagnosticSummary(event))
    }

    private fun diagnosticSummary(event: String): String =
        "NVST audio event=$event droppedOpusPackets=$droppedOpusPackets " +
            "droppedPcmBytes=$droppedPcmBytes pendingPcmBytes=$pendingBytes peakPendingPcmBytes=$peakPendingBytes"

    fun close() {
        try {
            NativeInputDiagnostics.addRetained(
                "nvst.audio-summary",
                "${diagnosticSummary("close")} trackUnderruns=${track.underrunCount}",
            )
        } finally {
            try { codec.stop() } finally {
                try { codec.release() } finally { track.release() }
            }
        }
    }
}
