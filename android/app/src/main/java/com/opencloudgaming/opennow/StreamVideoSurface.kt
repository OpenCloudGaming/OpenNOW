package com.opencloudgaming.opennow

import android.content.Context
import android.view.Gravity
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.widget.FrameLayout
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.findRootCoordinates
import org.webrtc.EglBase
import org.webrtc.RendererCommon
import org.webrtc.SurfaceViewRenderer
import org.webrtc.VideoFrame
import org.webrtc.VideoSink

/** Uses the live renderer layout for input, including the enclosing Compose zoom and pan. */
internal class StreamInputLayout {
    var renderer: StreamVideoSurface? = null
    var coordinates: LayoutCoordinates? = null

    fun windowOriginInRoot(): Offset {
        val layout = coordinates?.takeIf { it.isAttached } ?: return Offset.Zero
        return layout.localToRoot(Offset.Zero) - layout.localToWindow(Offset.Zero)
    }

    fun rootSize() = coordinates?.takeIf { it.isAttached }?.findRootCoordinates()?.size

    fun videoBounds(eventOriginInRoot: Offset? = null): StreamVideoBounds? {
        val layout = coordinates?.takeIf { it.isAttached } ?: return null
        val video = renderer?.laidOutVideoBounds() ?: return null
        // Activity events are window-local. Compose interop events are translated from the root
        // to the receiving node's origin but still use the root's pixel scale.
        fun inEventSpace(point: Offset): Offset = if (eventOriginInRoot == null) {
            layout.localToWindow(point)
        } else {
            layout.localToRoot(point) - eventOriginInRoot
        }
        val start = inEventSpace(Offset(video.left, video.top))
        val end = inEventSpace(Offset(video.left + video.width, video.top + video.height))
        val width = end.x - start.x
        val height = end.y - start.y
        return if (width > 0f && height > 0f) StreamVideoBounds(start.x, start.y, width, height) else null
    }
}

internal fun aspectFitStreamSurfaceSize(
    frameWidth: Int,
    frameHeight: Int,
    containerWidth: Int,
    containerHeight: Int,
): Pair<Int, Int> {
    if (frameWidth <= 0 || frameHeight <= 0 || containerWidth <= 0 || containerHeight <= 0) {
        return containerWidth.coerceAtLeast(0) to containerHeight.coerceAtLeast(0)
    }
    val scale = minOf(
        containerWidth.toFloat() / frameWidth,
        containerHeight.toFloat() / frameHeight,
    )
    return (frameWidth * scale).toInt().coerceIn(1, containerWidth) to
        (frameHeight * scale).toInt().coerceIn(1, containerHeight)
}

internal enum class StreamVideoScale { Fit, Stretch, Crop }

/** Owns separate surface producers so MediaCodec and EGL never connect to the same Surface. */
class StreamVideoSurface(context: Context, private val hdr: Boolean, preferDirectSdr: Boolean = false) : FrameLayout(context), VideoSink {
    private val sdr = if (hdr) null else object : SurfaceViewRenderer(context) {
        override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
            // WebRTC applies the holder size synchronously. Switching to a layout-sized
            // surface while the child still has its old fit bounds can leave Android 14
            // clipping the new buffer to the old width. Change both in the same layout.
            applyHardwareScaler()
            val frame = decodedSize
            if (stretchToFit && frame != null) {
                // WebRTC derives its EGL crop from these layout arguments. Give it the full
                // decoded aspect while the actual SurfaceView spans the destination viewport.
                super.onLayout(changed, 0, 0, frame.first, frame.second)
            } else {
                super.onLayout(changed, left, top, right, bottom)
            }
        }
    }
    private val direct = if (hdr || preferDirectSdr) SurfaceView(context) else null
    private val surfaces = listOfNotNull(direct, sdr)
    @Volatile private var textureRequired = !preferDirectSdr
    @Volatile internal var acceptingFrames = true
        private set
    private var released = false
    internal val prefersDirectSdr: Boolean get() = !hdr && direct != null && !textureRequired && acceptingFrames
    private val surfaceView: SurfaceView get() = if (hdr || prefersDirectSdr) direct!! else sdr!!
    val holder: SurfaceHolder get() = surfaceView.holder
    @Volatile internal var decoderTarget: DecoderSurfaceTarget? = null
        private set
    private var events: RendererCommon.RendererEvents? = null
    @Volatile private var decodedSize: Pair<Int, Int>? = null
    private var videoScale = StreamVideoScale.Fit
    internal val stretchToFit get() = videoScale == StreamVideoScale.Stretch
    private var hardwareScalerRequested = false
    private var hardwareScalerActive = false
    private var firstFrame = true
    @Volatile private var recordingSink: VideoSink? = null

    // SDR can switch to texture frames before recording; HDR must keep opaque ten-bit output.
    internal val supportsDirectRecording: Boolean get() = sdr != null
    internal fun currentDecodedSize(): Pair<Int, Int>? = decodedSize

    internal fun laidOutVideoBounds(): StreamVideoBounds? {
        if (!acceptingFrames || decodedSize == null || !isAttachedToWindow || width <= 0 || height <= 0) return null
        val video = surfaceView
        if (video.visibility != VISIBLE || video.width <= 0 || video.height <= 0) return null
        return StreamVideoBounds(video.x, video.y, video.width.toFloat(), video.height.toFloat())
    }

    /** Copies only the active video layer, including the direct decoder path. Call on the UI thread. */
    internal suspend fun captureScreenshot(): android.graphics.Bitmap {
        check(acceptingFrames && currentDecodedSize() != null) { "No video frame available" }
        val source = surfaceView
        return copyStreamScreenshot(source) { acceptingFrames && surfaceView === source }
    }

    internal fun setRecordingSink(sink: VideoSink?) {
        if (sink != null) requestTextureOutput("recording needs texture frames")
        recordingSink = sink
    }

    internal fun addSurfaceCallback(callback: SurfaceHolder.Callback) = surfaces.forEach { it.holder.addCallback(callback) }
    internal fun removeSurfaceCallback(callback: SurfaceHolder.Callback) = surfaces.forEach { it.holder.removeCallback(callback) }

    internal fun requestTextureOutput(reason: String) {
        if (hdr || !acceptingFrames || textureRequired) return
        // Decoder workers observe the flag immediately. View mutations remain on the UI thread.
        textureRequired = true
        decoderTarget = null
        NativeInputDiagnostics.addRetained("surface-fallback", "video output switched to EGL textures reason=$reason")
        post {
            if (acceptingFrames) {
                direct?.visibility = GONE
                sdr?.visibility = VISIBLE
                requestLayout()
            }
        }
    }

    init {
        clipChildren = false
        clipToPadding = false
        surfaces.forEach { child ->
            child.visibility = if (child === surfaceView) VISIBLE else GONE
            addView(child, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT, Gravity.CENTER))
        }
        direct?.holder?.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                decoderTarget = when {
                    !acceptingFrames || (!hdr && !prefersDirectSdr) -> null
                    hdr && StreamHdr.displayProfile(context) == null -> null
                    else -> DecoderSurfaceTarget(holder.surface)
                }
                if (hdr && acceptingFrames && decoderTarget == null) NativeInputDiagnostics.add("HDR surface unavailable: display no longer supports HDR10")
            }
            override fun surfaceDestroyed(holder: SurfaceHolder) { decoderTarget = null }
            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = Unit
        })
    }

    fun init(context: EglBase.Context, events: RendererCommon.RendererEvents, config: IntArray,
        drawer: RendererCommon.GlDrawer) {
        this.events = events
        sdr?.init(context, object : RendererCommon.RendererEvents {
            override fun onFirstFrameRendered() {
                if (acceptingFrames) events.onFirstFrameRendered()
            }
            override fun onFrameResolutionChanged(width: Int, height: Int, rotation: Int) {
                if (!acceptingFrames) return
                val quarterTurns = ((rotation % 360) + 360) % 360
                publishSize(if (quarterTurns == 90 || quarterTurns == 270) height else width,
                    if (quarterTurns == 90 || quarterTurns == 270) width else height)
                events.onFrameResolutionChanged(width, height, rotation)
            }
        }, config, drawer)
    }

    private fun publishSize(width: Int, height: Int): Boolean {
        val previous = decodedSize
        if (width <= 0 || height <= 0 || (previous?.first == width && previous.second == height)) return false
        decodedSize = width to height
        post {
            // The EGL crop must be recomputed even if a stretched view stays the same size.
            sdr?.requestLayout()
            requestLayout()
        }
        return true
    }

    override fun onFrame(frame: VideoFrame) {
        if (!acceptingFrames) return
        val opaque = frame.buffer as? MediaCodecSurfaceBuffer
        if (opaque != null) {
            if ((!hdr && !prefersDirectSdr) || !opaque.present()) return
            if (publishSize(frame.rotatedWidth, frame.rotatedHeight)) {
                events?.onFrameResolutionChanged(frame.rotatedWidth, frame.rotatedHeight, 0)
            }
            if (firstFrame) {
                firstFrame = false
                events?.onFirstFrameRendered()
            }
        } else if (sdr != null) {
            // A renderer may be recreated while an existing decoder has already fallen back.
            // Follow the frame type rather than leaving that new direct surface black.
            if (prefersDirectSdr) requestTextureOutput("decoder produced texture frames")
            publishSize(frame.rotatedWidth, frame.rotatedHeight)
            recordingSink?.onFrame(frame)
            sdr.onFrame(frame)
        }
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        val frame = decodedSize
        // Direct MediaCodec uses SCALE_TO_FIT. Size the actual output plane so OEM
        // compositors do not have to honor a separate View transform for stretch.
        // Crop also uses the full viewport, but lets WebRTC use the viewport aspect
        // in onLayout so it center-crops the texture instead of stretching it.
        val (videoWidth, videoHeight) = if (videoScale != StreamVideoScale.Fit) {
            width to height
        } else {
            aspectFitStreamSurfaceSize(frame?.first ?: 0, frame?.second ?: 0, width, height)
        }
        val x = (width - videoWidth) / 2
        val y = (height - videoHeight) / 2
        surfaces.forEach { surface ->
            surface.layout(x, y, x + videoWidth, y + videoHeight)
        }
    }

    fun setEnableHardwareScaler(enabled: Boolean) {
        hardwareScalerRequested = enabled
        applyHardwareScaler()
    }

    private fun applyHardwareScaler() {
        val enabled = hardwareScalerRequested && !stretchToFit
        if (hardwareScalerActive == enabled) return
        hardwareScalerActive = enabled
        // WebRTC sizes fixed buffers for a center crop. Stretch needs the entire picture
        // at the destination aspect, so draw into a layout-sized EGL buffer in that mode.
        sdr?.setEnableHardwareScaler(enabled)
    }

    fun setMirror(mirror: Boolean) { sdr?.setMirror(mirror) }
    fun setScalingType(type: RendererCommon.ScalingType) { sdr?.setScalingType(type) }

    fun updateStretchToFit(enabled: Boolean) {
        updateVideoScale(if (enabled) StreamVideoScale.Stretch else StreamVideoScale.Fit)
    }

    internal fun updateVideoScale(scale: StreamVideoScale) {
        if (videoScale == scale) return
        videoScale = scale
        sdr?.requestLayout()
        requestLayout()
    }

    /** Called on Main before the native worker tears down the renderer. */
    internal fun prepareForRelease() {
        acceptingFrames = false
        recordingSink = null
        decoderTarget = null
        // Hide the retiring view without asking SurfaceView to destroy its EGL window while
        // WebRTC can still be inside eglSwapBuffers. Android can still detach the view itself.
        alpha = 0f
    }

    /** Called on the native lifecycle worker. WebRTC waits for its EGL thread here. */
    internal fun release() {
        if (released) return
        released = true
        sdr?.release()
        post { visibility = GONE }
    }
}
