package com.opencloudgaming.opennow

import android.media.MediaCodecList
import android.media.MediaExtractor
import android.media.MediaFormat
import android.os.Bundle
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.viewinterop.AndroidView
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.nio.ByteBuffer
import java.util.Locale
import java.util.concurrent.locks.LockSupport
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.webrtc.EglBase
import org.webrtc.GlRectDrawer
import org.webrtc.HardwareVideoDecoderFactory
import org.webrtc.PlatformSoftwareVideoDecoderFactory
import org.webrtc.RendererCommon
import org.webrtc.VideoCodecInfo
import org.webrtc.VideoCodecStatus
import org.webrtc.VideoDecoder
import org.webrtc.WrappedNativeVideoDecoder

/**
 * Opt in with -e cadence direct|texture|default and optionally -e burst true. Supply a one-second
 * constant-rate AVC/HEVC MP4 (one GOP, no B frames) in the target app's cache/cadence.mp4.
 * Measures decoder callbacks including texture delivery, not physical panel presentation.
 */
class StreamCadenceInstrumentedTest {
    @get:Rule val compose = createComposeRule()

    @Test fun cadence() {
        val args = InstrumentationRegistry.getArguments()
        val path = args.getString("cadence")
        assumeTrue(path == "direct" || path == "texture" || path == "default")
        val burst = args.getString("burst").toBoolean()
        val stallMs = args.getString("stallMs")?.toInt() ?: 0
        require(stallMs in 0..500 && !(stallMs > 0 && burst)) { "Select burst or a single 1–500 ms delivery stall" }
        val standard = args.getString("standardLowLatency").toBoolean()
        val playback = path == "default" || args.getString("playback").toBoolean()
        require(!playback || !standard) { "The playback factory selects its own latency flags" }
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val clip = loadClip(File(context.cacheDir, "cadence.mp4"))
        val tv = isAndroidTvProfile(context)
        val direct = if (path == "default") {
            val settings = firstInstallSettings(BuildConfig.PLAY_STORE_RELEASE, androidTvProfile = tv).stream.copy(
                resolution = "${clip.width}x${clip.height}",
                fps = clip.fps,
                codec = if (clip.mime == "video/avc") VideoCodec.H264 else VideoCodec.H265,
            )
            shouldPreferDirectSdrSurface(settings, androidTvProfile = tv)
        } else path == "direct"
        WebRtcRuntime.ensureInitialized(context)
        val egl = EglBase.create()
        var view: StreamVideoSurface? = null
        try {
            compose.setContent {
                AndroidView(modifier = Modifier.fillMaxSize(), factory = {
                    StreamVideoSurface(it, hdr = false, preferDirectSdr = direct).also { renderer ->
                        view = renderer
                        renderer.init(egl.eglBaseContext, object : RendererCommon.RendererEvents {
                            override fun onFirstFrameRendered() = Unit
                            override fun onFrameResolutionChanged(width: Int, height: Int, rotation: Int) = Unit
                        }, EglBase.CONFIG_PLAIN, GlRectDrawer())
                        renderer.setScalingType(RendererCommon.ScalingType.SCALE_ASPECT_FIT)
                        renderer.setEnableHardwareScaler(true)
                    }
                })
            }
            val renderer = compose.runOnIdle { checkNotNull(view) }
            compose.waitUntil(10_000) {
                renderer.holder.surface.isValid && renderer.width > 0 && (!direct || renderer.decoderTarget != null)
            }
            compose.runOnIdle { renderer.holder.surface.requestStreamFrameRate(clip.fps) }
            val decoder: VideoDecoder
            val name: String
            val info = VideoCodecInfo(if (clip.mime == "video/avc") "H264" else "H265", emptyMap(), emptyList())
            if (playback) {
                decoder = checkNotNull(OpenNowVideoDecoderFactory(
                    egl.eglBaseContext,
                    requestedFps = { clip.fps },
                    androidTv = tv,
                    decoderSurface = { renderer.decoderTarget },
                    directSdrEnabled = { renderer.prefersDirectSdr },
                    requestTextureOutput = { renderer.requestTextureOutput(it) },
                ).createDecoder(info)) { "No playback decoder for ${clip.mime}" }
                // WebRTC drives these through JNI. Even getImplementationName throws in Java.
                assumeTrue("Playback requires a Java-callable decoder", decoder !is WrappedNativeVideoDecoder)
                name = decoder.implementationName
            } else if (direct) {
                name = checkNotNull(MediaCodecList(MediaCodecList.REGULAR_CODECS)
                    .findDecoderForFormat(MediaFormat.createVideoFormat(clip.mime, clip.width, clip.height)))
                decoder = MediaCodecSurfaceVideoDecoder(clip.fps, { renderer.decoderTarget }, hdr = false) { w, h, rate ->
                    val format = MediaFormat.createVideoFormat(clip.mime, w, h)
                    LowLatencyVideoDecoder.applyStreamFormat(format, name, rate, false, standard)
                    SurfaceDecoderConfiguration(name, format) { codec ->
                        LowLatencyVideoDecoder.applyStreamParameters({ codec.setParameters(it) }, false, standard)
                    }
                }
            } else {
                val delegate = HardwareVideoDecoderFactory(egl.eglBaseContext).createDecoder(info)
                    ?: PlatformSoftwareVideoDecoderFactory(egl.eglBaseContext).createDecoder(info)
                    ?: error("No texture decoder for ${clip.mime}")
                name = delegate.implementationName
                decoder = LowLatencyVideoDecoder(delegate, clip.fps, lowLatencyEnabled = false, standardLowLatencyEnabled = standard)
            }
            // The playback factory exposes a wrapper name and may select a fallback at init.
            val rawPolicy = if (!playback) {
                val rateSupported = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.firstOrNull { it.name == name }
                    ?.getCapabilitiesForType(clip.mime)?.videoCapabilities
                    ?.areSizeAndRateSupported(clip.width, clip.height, clip.fps.toDouble())
                val supported = supportsStandardLowLatencyDecoder(name, clip.mime)
                check(!standard || supported) { "$name does not advertise low-latency support" }
                instrumentation.sendStatus(2, Bundle().apply { putString("sizeRateSupported", rateSupported.toString()) })
                "standard=$standard supported=$supported"
            } else null
            val result = runClip(clip, decoder, renderer, burst, stallMs)
            val policy = rawPolicy ?: "playback=true directActive=${renderer.prefersDirectSdr}"
            val summary = "path=$path decoder=$name ${clip.width}x${clip.height}@${clip.fps} burst=$burst $policy $result"
            instrumentation.sendStatus(2, Bundle().apply { putString("cadence", summary) })
        } finally {
            compose.runOnIdle { view?.prepareForRelease() }
            view?.release()
            egl.release()
        }
    }

    private fun runClip(
        clip: Clip,
        decoder: VideoDecoder,
        renderer: StreamVideoSurface,
        burst: Boolean,
        stallMs: Int,
    ): String {
        val total = clip.fps * 8
        val arrivals = LongArray(total)
        val timestamps = LongArray(total)
        var callbacks = 0
        var rejected = 0
        var warmupEnd = Long.MAX_VALUE
        var recoveryWindow = Long.MAX_VALUE
        try {
            val status = decoder.initDecode(VideoDecoder.Settings(2, clip.width, clip.height)) { frame, _, _ ->
                val now = System.nanoTime()
                if (callbacks < total) {
                    arrivals[callbacks] = now
                    timestamps[callbacks++] = frame.timestampNs
                }
                renderer.onFrame(frame)
            }
            check(status == VideoCodecStatus.OK) { "Decoder init failed: $status" }
            val info = VideoDecoder.DecodeInfo(false, 0)
            val start = System.nanoTime()
            repeat(total) { index ->
                val sample = clip.samples[index % clip.samples.size]
                val slot = if (burst && index % 10 == 8) index + 1 else index
                val nominal = start + slot * 1_000_000_000L / clip.fps
                // Hold complete inputs in order, then release the backlog together.
                // This exercises decoder recovery, independent of a network's base RTT.
                val due = if (stallMs > 0 && index >= 3 * clip.fps) {
                    maxOf(nominal, start + 3_000_000_000L + stallMs * 1_000_000L)
                } else nominal
                while (true) {
                    val remaining = due - System.nanoTime()
                    if (remaining <= 0L) break
                    LockSupport.parkNanos(remaining)
                }
                val sent = System.nanoTime()
                if (index == clip.fps) warmupEnd = sent / 1_000 * 1_000
                if (index == 4 * clip.fps) recoveryWindow = sent / 1_000 * 1_000
                val image = nvstEncodedImage(sample.data.duplicate(), sent, sample.key) {}
                try {
                    if (decoder.decode(image, info) != VideoCodecStatus.OK) rejected++
                } finally { image.release() }
            }
            Thread.sleep(500) // Drain the last decoded outputs before synchronously stopping the workers.
        } finally {
            check(decoder.release() == VideoCodecStatus.OK) { "Decoder release failed" }
        }
        val measured = (0 until callbacks).filter { timestamps[it] >= warmupEnd }
        check(measured.size >= 2) {
            "No steady decoder output: callbacks=$callbacks/$total rejected=$rejected " +
                "failure=${(decoder as? MediaCodecSurfaceVideoDecoder)?.failureReason}"
        }
        val delays = measured.map { arrivals[it] - timestamps[it] }
        val gaps = measured.zipWithNext { a, b -> arrivals[b] - arrivals[a] }
        fun p95Ms(values: List<Long>): String {
            val p95 = values.sorted()[(values.size * 95 - 1) / 100]
            return String.format(Locale.US, "%.3f", p95 / 1_000_000.0)
        }
        val recovery = if (stallMs > 0) {
            val recovered = measured.count { timestamps[it] >= recoveryWindow }
            " stallMs=$stallMs finalFourSeconds=$recovered/${clip.fps * 4}"
        } else ""
        return "callbacks=$callbacks/$total rejected=$rejected measured=${measured.size}/${clip.fps * 7} " +
            "p95DelayMs=${p95Ms(delays)} p95GapMs=${p95Ms(gaps)} " +
            "longGaps=${gaps.count { it > 1_500_000_000L / clip.fps }}$recovery"
    }

    private class Sample(val data: ByteBuffer, val key: Boolean)
    private class Clip(val mime: String, val width: Int, val height: Int, val fps: Int, val samples: List<Sample>)

    private fun loadClip(file: File): Clip {
        require(file.length() in 1L..32L * 1024 * 1024) { "Supply a one-second MP4 up to 32 MiB" }
        val extractor = MediaExtractor()
        try {
            extractor.setDataSource(file.absolutePath)
            val track = (0 until extractor.trackCount).first {
                extractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME) in listOf("video/avc", "video/hevc")
            }
            extractor.selectTrack(track)
            val format = extractor.getTrackFormat(track)
            val headers = listOfNotNull(format.getByteBuffer("csd-0"), format.getByteBuffer("csd-1"))
            val scratch = ByteBuffer.allocateDirect(4 * 1024 * 1024)
            val samples = mutableListOf<Sample>()
            do {
                scratch.clear()
                val size = extractor.readSampleData(scratch, 0)
                if (size < 0) break
                scratch.position(0).limit(size)
                val key = extractor.sampleFlags and MediaExtractor.SAMPLE_FLAG_SYNC != 0
                require(samples.size < 360 && key == samples.isEmpty()) { "Expected one closed GOP" }
                val prefix = if (key) headers else emptyList()
                val data = ByteBuffer.allocateDirect(size + prefix.sumOf { it.remaining() })
                prefix.forEach { data.put(it.duplicate()) }
                data.put(scratch).flip()
                samples.add(Sample(data, key))
            } while (extractor.advance())
            require(samples.isNotEmpty() && samples.size == format.getInteger(MediaFormat.KEY_FRAME_RATE)) {
                "Supply exactly one second of constant-rate video"
            }
            return Clip(checkNotNull(format.getString(MediaFormat.KEY_MIME)),
                format.getInteger(MediaFormat.KEY_WIDTH), format.getInteger(MediaFormat.KEY_HEIGHT),
                samples.size, samples)
        } finally { extractor.release() }
    }
}
