package com.opencloudgaming.opennow

import android.graphics.Color
import android.graphics.Bitmap
import android.media.MediaExtractor
import android.media.MediaFormat
import android.net.Uri
import android.opengl.EGL14
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.test.platform.app.InstrumentationRegistry
import com.opencloudgaming.opennow.xbox.XboxVideoSurface
import com.opencloudgaming.opennow.xbox.api.XCloudApiClient
import com.opencloudgaming.opennow.xbox.input.GamepadInputHandler
import com.opencloudgaming.opennow.xbox.webrtc.XCloudWebRtcClient
import java.io.File
import java.nio.ByteBuffer
import java.util.concurrent.CountDownLatch
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.webrtc.EglBase
import org.webrtc.GlRectDrawer
import org.webrtc.JavaI420Buffer
import org.webrtc.PeerConnectionFactory
import org.webrtc.RendererCommon
import org.webrtc.VideoFrame
import kotlin.math.roundToInt

class StreamVideoSurfaceInstrumentedTest {
    @get:Rule val compose = createComposeRule()

    @Test fun repeatedMakeCurrentSkipsTheEglLockForTheBoundContextAndSurface() {
        val connection = EglBase.EglConnection.createEgl14(EglBase.CONFIG_PIXEL_BUFFER)
        val egl = EglBase.create(connection)
        val secondSurface = EglBase.create(connection)
        connection.release()
        val lockHeld = CountDownLatch(1)
        val madeCurrent = CountDownLatch(1)
        val otherEglWorker = FutureTask {
            synchronized(EglBase.lock) {
                lockHeld.countDown()
                madeCurrent.await(3, TimeUnit.SECONDS)
            }
        }
        try {
            egl.createPbufferSurface(8, 8)
            egl.makeCurrent()
            val context = EGL14.eglGetCurrentContext()
            val originalSurface = EGL14.eglGetCurrentSurface(EGL14.EGL_DRAW)
            assertEquals(context, EGL14.eglGetCurrentContext())

            Thread(otherEglWorker, "test-shared-egl-lock").start()
            assertTrue(lockHeld.await(3, TimeUnit.SECONDS))
            egl.makeCurrent()
            madeCurrent.countDown()
            assertTrue("Repeated makeCurrent waited for the shared EGL lock", otherEglWorker.get(3, TimeUnit.SECONDS))

            secondSurface.createPbufferSurface(16, 16)
            secondSurface.makeCurrent()
            assertEquals(context, EGL14.eglGetCurrentContext())
            assertFalse(originalSurface == EGL14.eglGetCurrentSurface(EGL14.EGL_DRAW))

            egl.detachCurrent()
            assertEquals(EGL14.EGL_NO_CONTEXT, EGL14.eglGetCurrentContext())
            egl.makeCurrent()
            assertEquals(context, EGL14.eglGetCurrentContext())
            assertEquals(originalSurface, EGL14.eglGetCurrentSurface(EGL14.EGL_DRAW))
        } finally {
            madeCurrent.countDown()
            secondSurface.release()
            egl.release()
        }
    }

    @Test fun savedStretchFillsDirectSurfaceOnFirstLaunchWithoutToggling() {
        val saved = OpenNowJson.encodeToString(AppSettings(stretchStreamToFit = true))
        val settings = loadAndroidSettings(saved, playStoreRelease = false)
        var renderer: StreamVideoSurface? = null
        compose.setContent {
            Box(Modifier.size(160.dp, 72.dp).background(androidx.compose.ui.graphics.Color.Black)) {
                AndroidView(
                    modifier = Modifier.fillMaxSize(),
                    factory = {
                        StreamVideoSurface(it, hdr = false, preferDirectSdr = true).also { view ->
                            renderer = view
                            view.updateStretchToFit(settings.stretchStreamToFit)
                        }
                    },
                )
            }
        }
        val surface = compose.runOnIdle { checkNotNull(renderer) }
        compose.waitUntil(5_000) { surface.holder.surface.isValid && surface.width > 0 }
        // Simulate a wide direct-decoder frame arriving after the initial viewport layout.
        val frame = VideoFrame(MediaCodecSurfaceBuffer(1680, 720) { it }, 0, System.nanoTime())
        try {
            surface.onFrame(frame)
        } finally {
            frame.release()
        }
        compose.runOnIdle {
            assertTrue(surface.stretchToFit)
            assertEquals(surface.width, surface.getChildAt(0).width)
            assertEquals(surface.height, surface.getChildAt(0).height)
        }
        val origin = IntArray(2)
        compose.runOnIdle { surface.getLocationOnScreen(origin) }
        val automation = InstrumentationRegistry.getInstrumentation().uiAutomation
        compose.waitUntil(5_000) {
            val canvas = surface.holder.lockCanvas() ?: return@waitUntil false
            try {
                canvas.drawColor(Color.WHITE)
            } finally {
                surface.holder.unlockCanvasAndPost(canvas)
            }
            val screenshot = automation.takeScreenshot() ?: return@waitUntil false
            try {
                val x = origin[0] + surface.width / 2
                Color.red(screenshot.getPixel(x, origin[1] + 2)) > 200 &&
                    Color.red(screenshot.getPixel(x, origin[1] + surface.height - 3)) > 200
            } finally {
                screenshot.recycle()
            }
        }
        // A full-HD frame on an ultrawide phone must return to equal side bars in fit mode.
        val hd = VideoFrame(MediaCodecSurfaceBuffer(1920, 1080) { it }, 0, System.nanoTime())
        try {
            surface.onFrame(hd)
        } finally {
            hd.release()
        }
        compose.runOnIdle { surface.updateStretchToFit(false) }
        compose.waitUntil(5_000) { surface.getChildAt(0).width in 1 until surface.width }
        compose.runOnIdle {
            val child = surface.getChildAt(0)
            assertEquals(surface.height * 16f / 9f, child.width.toFloat(), 1f)
            assertEquals(child.left.toFloat(), (surface.width - child.right).toFloat(), 1f)
            surface.updateStretchToFit(true)
        }
        compose.waitUntil(5_000) { surface.getChildAt(0).width == surface.width }
        compose.runOnIdle {
            assertEquals(StreamVideoBounds(0f, 0f, surface.width.toFloat(), surface.height.toFloat()),
                surface.laidOutVideoBounds())
        }
    }

    @Test fun stretchFillsTheViewportAcrossDecodedAspectChangesAndCanBeTurnedOff() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        PeerConnectionFactory.initialize(PeerConnectionFactory.InitializationOptions.builder(context).createInitializationOptions())
        val egl = EglBase.create()
        val stretch = mutableStateOf(false)
        var createdSurface: StreamVideoSurface? = null
        try {
            compose.setContent {
                Box(Modifier.size(160.dp, 72.dp).background(androidx.compose.ui.graphics.Color.Black)) {
                    AndroidView(
                        modifier = Modifier.fillMaxSize(),
                        factory = {
                            StreamVideoSurface(it, hdr = false).also { view ->
                                createdSurface = view
                                view.init(egl.eglBaseContext, object : RendererCommon.RendererEvents {
                                    override fun onFirstFrameRendered() = Unit
                                    override fun onFrameResolutionChanged(width: Int, height: Int, rotation: Int) = Unit
                                }, EglBase.CONFIG_PLAIN, GlRectDrawer())
                                view.setScalingType(RendererCommon.ScalingType.SCALE_ASPECT_FIT)
                                view.setEnableHardwareScaler(true)
                            }
                        },
                        update = { it.updateStretchToFit(stretch.value) },
                    )
                }
            }
            val surface = compose.runOnIdle { checkNotNull(createdSurface) }
            compose.waitUntil(5_000) { surface.holder.surface.isValid && surface.width > 0 }
            val origin = IntArray(2)
            compose.runOnIdle { surface.getLocationOnScreen(origin) }
            val centerX = origin[0] + surface.width / 2
            val centerY = origin[1] + surface.height / 2
            val nearLeft = origin[0] + 3
            val nearTop = origin[1] + 3

            fun awaitVideoEdges(leftFilled: Boolean, topFilled: Boolean, frameWidth: Int = 160) {
                awaitVideoPixels(surface, frameWidth, 90) { screenshot ->
                    val center = Color.red(screenshot.getPixel(centerX, centerY))
                    val left = Color.red(screenshot.getPixel(nearLeft, centerY))
                    val top = Color.red(screenshot.getPixel(centerX, nearTop))
                    center > 200 &&
                        (if (leftFilled) left > 200 else left < 20) &&
                        (if (topFilled) top > 200 else top < 20)
                }
            }

            awaitVideoEdges(leftFilled = false, topFilled = true)
            compose.runOnIdle { stretch.value = true }
            fun assertUncroppedStretch(frameWidth: Int) {
                // A solid frame would also pass if WebRTC center-cropped it to fill the view.
                awaitVideoPixels(surface, frameWidth, 90, borderOnly = true) { screenshot ->
                    fun bright(x: Int, y: Int) = Color.red(screenshot.getPixel(x, y)) > 200
                    !bright(centerX, centerY) && bright(nearLeft, centerY) && bright(centerX, nearTop) &&
                        bright(origin[0] + surface.width - 4, centerY) && bright(centerX, origin[1] + surface.height - 4)
                }
            }
            assertUncroppedStretch(160)
            compose.runOnIdle {
                assertEquals(surface.width, surface.holder.surfaceFrame.width())
                assertEquals(surface.height, surface.holder.surfaceFrame.height())
            }
            // Clear the previous border so a queued screenshot cannot satisfy the next check.
            awaitVideoEdges(leftFilled = true, topFilled = true)
            assertUncroppedStretch(256)
            compose.runOnIdle { assertEquals(256 to 90, surface.currentDecodedSize()) }
            compose.runOnIdle { stretch.value = false }
            awaitVideoEdges(leftFilled = true, topFilled = false, frameWidth = 256)
        } finally {
            withContext(Dispatchers.IO) {
                createdSurface?.release()
                egl.release()
            }
        }
    }

    @Test fun xboxCapturesVideoBelowOverlaysAndFinalizesRecordingOnExit() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        WebRtcRuntime.ensureInitialized(context)
        val surface = compose.runOnIdle { StreamVideoSurface(context, hdr = false) }
        val options = StreamSettings(recordingFps = 30)
        val client = XCloudWebRtcClient(
            context, XCloudApiClient(), this, surface, GamepadInputHandler {}, options,
            isHudEnabled = { false }, onStats = {}, onSessionEnded = { _, _, _ -> },
        )
        val capture = client.capture
        val output = File.createTempFile("xbox-test-", ".mp4", context.cacheDir)
        try {
            compose.runOnIdle { client.initRenderer {} }
            compose.setContent {
                Box(Modifier.size(200.dp, 120.dp)) {
                    XboxVideoSurface(surface, XboxScreenFit.Fit)
                    Box(Modifier.fillMaxSize().background(androidx.compose.ui.graphics.Color.Red))
                }
            }
            compose.waitUntil(5_000) { surface.holder.surface.isValid && surface.width > 0 }
            assertFalse(capture.canStartStreamRecording())
            submitFrame(surface, 640, 360, white = true)
            compose.waitForIdle()
            assertTrue(compose.runOnIdle { capture.startStreamRecording(Uri.fromFile(output), options) })
            compose.waitUntil(10_000) { capture.recordingPhase.value != StreamRecorderPhase.Starting }
            assertEquals(capture.recordingError.value, StreamRecorderPhase.Recording, capture.recordingPhase.value)
            val pcm = ByteBuffer.allocateDirect(480 * 2 * 2)
            repeat(60) { tick ->
                if (tick % 3 == 0) submitFrame(surface, 640, 360, white = true)
                capture.onData(pcm, 16, 48_000, 2, 480, 0L)
                kotlinx.coroutines.delay(10)
            }
            val image = withContext(Dispatchers.Main) { capture.captureStreamScreenshot() }
            try {
                val center = image.getPixel(image.width / 2, image.height / 2)
                assertTrue(Color.green(center) > 200 && Color.blue(center) > 200)
            } finally {
                image.recycle()
            }
            withContext(Dispatchers.Main) { client.close() }
            assertFalse(capture.canStartStreamRecording())
            assertEquals(capture.recordingError.value, StreamRecorderPhase.Finished, capture.recordingPhase.value)
            val extractor = MediaExtractor()
            try {
                extractor.setDataSource(output.absolutePath)
                val formats = (0 until extractor.trackCount).map { index ->
                    extractor.selectTrack(index)
                    extractor.getTrackFormat(index).getString(MediaFormat.KEY_MIME)
                }
                assertEquals(setOf("video/avc", "audio/mp4a-latm"), formats.toSet())
                val tracks = mutableSetOf<Int>()
                while (extractor.sampleTrackIndex >= 0) {
                    tracks.add(extractor.sampleTrackIndex)
                    if (!extractor.advance()) break
                }
                assertEquals(2, tracks.size)
            } finally {
                extractor.release()
            }
        } finally {
            withContext(Dispatchers.Main) { client.close() }
            output.delete()
        }
    }

    @Test fun xboxFitModesKeepTheWholeBorderExceptForExplicitCrop() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        PeerConnectionFactory.initialize(PeerConnectionFactory.InitializationOptions.builder(context).createInitializationOptions())
        val egl = EglBase.create()
        val fit = mutableStateOf(XboxScreenFit.Fit)
        val surface = compose.runOnIdle {
            StreamVideoSurface(context, hdr = false).apply {
                init(egl.eglBaseContext, object : RendererCommon.RendererEvents {
                    override fun onFirstFrameRendered() = Unit
                    override fun onFrameResolutionChanged(width: Int, height: Int, rotation: Int) = Unit
                }, EglBase.CONFIG_PLAIN, GlRectDrawer())
                setEnableHardwareScaler(false)
                setScalingType(RendererCommon.ScalingType.SCALE_ASPECT_FIT)
            }
        }
        try {
            val inset = 24
            val touches = mutableListOf<TouchRecord>()
            val fingers = NativeTouchDispatcher { touches.addAll(it) }
            compose.setContent {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    Box(Modifier.size(200.dp, 90.dp).background(androidx.compose.ui.graphics.Color.Black)) {
                        XboxVideoSurface(surface, fit.value, WindowInsets(left = inset), fingers)
                    }
                }
            }
            compose.waitUntil(5_000) { surface.holder.surface.isValid && surface.width > 0 }
            val safeWidth = surface.width
            val origin = IntArray(2)
            compose.runOnIdle { surface.getLocationOnScreen(origin) }
            val left = origin[0]
            val top = origin[1]
            val centerX = left + safeWidth / 2
            val centerY = top + surface.height / 2
            fun checkEdges(mode: XboxScreenFit, sides: Boolean, ends: Boolean) {
                compose.runOnIdle { fit.value = mode }
                val edge = if (mode == XboxScreenFit.NoMargins) left - inset else left
                compose.waitUntil(5_000) { surface.width == safeWidth + left - edge }
                awaitVideoPixels(surface, 160, 90, borderOnly = true) { image ->
                    fun white(x: Int, y: Int) = Color.red(image.getPixel(x, y)) > 200
                    !white(centerX, centerY) && white(edge + 3, centerY) == sides &&
                        white(left + safeWidth - 4, centerY) == sides &&
                        white(centerX, top + 3) == ends && white(centerX, top + surface.height - 4) == ends
                }
            }
            checkEdges(XboxScreenFit.Fit, sides = false, ends = true)
            compose.onRoot().performTouchInput {
                down(0, Offset(centerX.toFloat(), centerY.toFloat()))
                down(1, Offset(centerX + 20f, centerY + 10f))
                moveBy(0, Offset(10f, 0f))
                up(1)
                up(0)
            }
            compose.runOnIdle {
                assertEquals(listOf(0, 1), touches.filter { it.phase == TouchPhase.DOWN }.map { it.slot })
                assertEquals(listOf(1, 0), touches.filter { it.phase == TouchPhase.UP }.map { it.slot })
                assertTrue(touches.any { it.phase == TouchPhase.MOVE })
                assertTrue(touches.first().x in 32368..33168)
            }
            checkEdges(XboxScreenFit.Stretch, sides = true, ends = true)
            checkEdges(XboxScreenFit.Fill, sides = true, ends = false)
            checkEdges(XboxScreenFit.NoMargins, sides = true, ends = true)
            checkEdges(XboxScreenFit.Fit, sides = false, ends = true)
        } finally {
            compose.runOnIdle { surface.prepareForRelease() }
            withContext(Dispatchers.IO) {
                surface.release()
                egl.release()
            }
        }
    }

    @Test fun touchTargetsFollowTheRenderedVideoWhenTheViewportMovesAndResizes() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        PeerConnectionFactory.initialize(PeerConnectionFactory.InitializationOptions.builder(context).createInitializationOptions())
        val egl = EglBase.create()
        val inputLayout = StreamInputLayout()
        val portrait = mutableStateOf(false)
        val stretch = mutableStateOf(false)
        val zoom = mutableStateOf(false)
        var viewport: LayoutCoordinates? = null
        try {
            compose.setContent {
                Box(Modifier.fillMaxSize().background(androidx.compose.ui.graphics.Color.Black)) {
                    Box(
                        Modifier
                            .offset(x = if (portrait.value) 40.dp else 12.dp, y = if (portrait.value) 48.dp else 18.dp)
                            .size(if (portrait.value) 92.dp else 184.dp, if (portrait.value) 156.dp else 88.dp)
                            .onGloballyPositioned { viewport = it },
                        contentAlignment = Alignment.Center,
                    ) {
                        // Use a renderer smaller than the input layer to exercise both offsets.
                        AndroidView(
                            modifier = Modifier
                                .size(if (portrait.value) 76.dp else 160.dp, if (portrait.value) 132.dp else 72.dp)
                                .graphicsLayer {
                                    scaleX = if (zoom.value) 1.1f else 1f
                                    scaleY = scaleX
                                    translationY = if (zoom.value) 4.dp.toPx() else 0f
                                }
                                .onGloballyPositioned { inputLayout.coordinates = it },
                            factory = {
                                StreamVideoSurface(it, hdr = false).also { surface ->
                                    inputLayout.renderer = surface
                                    surface.init(egl.eglBaseContext, object : RendererCommon.RendererEvents {
                                        override fun onFirstFrameRendered() = Unit
                                        override fun onFrameResolutionChanged(width: Int, height: Int, rotation: Int) = Unit
                                    }, EglBase.CONFIG_PLAIN, GlRectDrawer())
                                    surface.setScalingType(RendererCommon.ScalingType.SCALE_ASPECT_FIT)
                                }
                            },
                            update = { it.updateStretchToFit(stretch.value) },
                        )
                    }
                }
            }
            val surface = compose.runOnIdle { checkNotNull(inputLayout.renderer) }
            compose.waitUntil(5_000) { surface.holder.surface.isValid && surface.width > 0 }
            submitFrame(surface, 160, 90, white = true)

            fun assertTouchAlignment() {
                val screenOrigin = IntArray(2)
                val (windowBounds, fingerLayerBounds, viewportOrigin) = compose.runOnIdle {
                    val layer = checkNotNull(viewport)
                    surface.rootView.getLocationOnScreen(screenOrigin)
                    Triple(
                        checkNotNull(inputLayout.videoBounds()),
                        checkNotNull(inputLayout.videoBounds(layer.localToRoot(Offset.Zero))),
                        layer.localToWindow(Offset.Zero),
                    )
                }
                val videoLeft = screenOrigin[0] + windowBounds.left.roundToInt()
                val videoTop = screenOrigin[1] + windowBounds.top.roundToInt()
                val videoRight = videoLeft + windowBounds.width.roundToInt()
                val videoBottom = videoTop + windowBounds.height.roundToInt()
                val targetX = videoLeft + (windowBounds.width * 0.75f).roundToInt()
                val targetY = videoTop + (windowBounds.height * 0.80f).roundToInt()
                awaitVideoPixels(surface, 160, 90) { screenshot ->
                    fun filled(x: Int, y: Int) = Color.red(screenshot.getPixel(x, y)) > 200
                    filled(videoLeft + 2, targetY) && !filled(videoLeft - 2, targetY) &&
                        filled(videoRight - 3, targetY) && !filled(videoRight + 2, targetY) &&
                        filled(targetX, videoTop + 2) && !filled(targetX, videoTop - 2) &&
                        filled(targetX, videoBottom - 3) && !filled(targetX, videoBottom + 2)
                }
                val tapX = (targetX - screenOrigin[0]).toFloat()
                val tapY = (targetY - screenOrigin[1]).toFloat()
                fun touch(bounds: StreamVideoBounds, x: Float, y: Float) = buildTouchBatch(
                    allocator = TouchSlotAllocator(),
                    phase = TouchPhase.DOWN,
                    pointers = listOf(TouchPointerSample(pointerId = 0, x = x, y = y)),
                    videoBounds = bounds,
                ).single()
                val nativeTouch = touch(windowBounds, tapX, tapY)
                assertEquals(0.75f, nativeTouch.x.toFloat() / TOUCH_COORDINATE_MAX, 0.01f)
                assertEquals(0.80f, nativeTouch.y.toFloat() / TOUCH_COORDINATE_MAX, 0.01f)
                assertEquals(nativeTouch, touch(fingerLayerBounds, tapX - viewportOrigin.x, tapY - viewportOrigin.y))
            }

            assertTouchAlignment()
            compose.runOnIdle { portrait.value = true }
            assertTouchAlignment()
            compose.runOnIdle { zoom.value = true }
            assertTouchAlignment()
            compose.runOnIdle { stretch.value = true }
            assertTouchAlignment()
        } finally {
            withContext(Dispatchers.IO) {
                inputLayout.renderer?.release()
                egl.release()
            }
        }
    }

    @Test fun retiringSurfaceDropsFramesBeforeReleasingItsEglWindow() = runBlocking {
        val context = androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().targetContext
        PeerConnectionFactory.initialize(PeerConnectionFactory.InitializationOptions.builder(context).createInitializationOptions())
        val egl = EglBase.create()
        var createdSurface: StreamVideoSurface? = null
        try {
            compose.setContent {
                AndroidView(
                    modifier = Modifier.size(160.dp, 90.dp),
                    factory = {
                        StreamVideoSurface(it, hdr = false).also { view ->
                            createdSurface = view
                            view.init(egl.eglBaseContext, object : RendererCommon.RendererEvents {
                                override fun onFirstFrameRendered() = Unit
                                override fun onFrameResolutionChanged(width: Int, height: Int, rotation: Int) = Unit
                            }, EglBase.CONFIG_PLAIN, GlRectDrawer())
                        }
                    },
                )
            }
            val surface = compose.runOnIdle { checkNotNull(createdSurface) }
            compose.waitUntil(5_000) { surface.holder.surface.isValid }
            submitFrame(surface, 160, 90)
            assertEquals(160 to 90, surface.currentDecodedSize())

            compose.runOnIdle {
                surface.prepareForRelease()
                assertFalse(surface.acceptingFrames)
                assertEquals(View.VISIBLE, surface.visibility)
                assertTrue(surface.holder.surface.isValid)
            }
            submitFrame(surface, 128, 72)
            assertEquals(160 to 90, surface.currentDecodedSize())

            withContext(Dispatchers.IO) { surface.release() }
            compose.waitUntil(5_000) { surface.visibility == View.GONE }
        } finally {
            withContext(Dispatchers.IO) {
                createdSurface?.release()
                egl.release()
            }
        }
    }

    private fun awaitVideoPixels(surface: StreamVideoSurface, width: Int, height: Int, borderOnly: Boolean = false, matches: (Bitmap) -> Boolean) {
        val automation = InstrumentationRegistry.getInstrumentation().uiAutomation
        compose.waitUntil(5_000) {
            // Resize and surface creation can drop the first frame while EGL catches up.
            submitFrame(surface, width, height, white = true, borderOnly = borderOnly)
            val screenshot = automation.takeScreenshot() ?: return@waitUntil false
            try {
                matches(screenshot)
            } finally {
                screenshot.recycle()
            }
        }
    }

    private fun submitFrame(surface: StreamVideoSurface, width: Int, height: Int, white: Boolean = false, borderOnly: Boolean = false) {
        val buffer = JavaI420Buffer.allocate(width, height)
        if (white) {
            fun fill(plane: ByteBuffer, value: Int) {
                for (index in 0 until plane.capacity()) plane.put(index, value.toByte())
            }
            fill(buffer.dataY, 235)
            if (borderOnly) {
                val yPlane = buffer.dataY
                for (y in 5 until height - 5) {
                    for (x in 5 until width - 5) yPlane.put(y * buffer.strideY + x, 16)
                }
            }
            fill(buffer.dataU, 128)
            fill(buffer.dataV, 128)
        }
        val frame = VideoFrame(buffer, 0, System.nanoTime())
        try {
            surface.onFrame(frame)
        } finally {
            frame.release()
        }
    }
}
