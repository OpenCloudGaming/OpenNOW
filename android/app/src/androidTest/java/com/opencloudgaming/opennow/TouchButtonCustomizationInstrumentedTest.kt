package com.opencloudgaming.opennow

import android.app.Activity
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.net.Uri
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.ActivityResultRegistryOwner
import androidx.activity.result.contract.ActivityResultContract
import androidx.core.app.ActivityOptionsCompat
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.semantics.SemanticsActions
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import java.io.File

class TouchButtonCustomizationInstrumentedTest {
    @get:Rule val compose = createComposeRule()

    @Test fun importedIconIsSavedWithTheButtonAndTravelsWithTheLayout() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val file = File.createTempFile("touch-icon", ".png", context.cacheDir)
        val original = Bitmap.createBitmap(512, 256, Bitmap.Config.ARGB_8888)
        original.eraseColor(Color.RED)
        Canvas(original).drawRect(256f, 0f, 512f, 256f, Paint().apply { color = Color.BLUE })
        file.outputStream().use { original.compress(Bitmap.CompressFormat.PNG, 100, it) }
        original.recycle()
        val owner = object : ActivityResultRegistryOwner {
            override val activityResultRegistry = object : ActivityResultRegistry() {
                override fun <I, O> onLaunch(
                    requestCode: Int,
                    contract: ActivityResultContract<I, O>,
                    input: I,
                    options: ActivityOptionsCompat?,
                ) {
                    val request = contract.createIntent(context, input)
                    assertEquals(Intent.ACTION_OPEN_DOCUMENT, request.action)
                    assertEquals("image/*", request.type)
                    assertTrue(request.flags and Intent.FLAG_ACTIVITY_NO_USER_ACTION != 0)
                    dispatchResult(requestCode, Activity.RESULT_OK, Intent().setData(Uri.fromFile(file)))
                }
            }
        }
        var touch by mutableStateOf(AndroidTouchSettings())
        compose.setContent {
            CompositionLocalProvider(LocalActivityResultRegistryOwner provides owner) {
                MaterialTheme { TouchButtonAppearanceEditor(touch) { touch = it } }
            }
        }
        try {
            compose.onNodeWithText("Customize buttons").performClick()
            compose.onNodeWithText("RT").performScrollTo().performClick()
            compose.onNodeWithText("Import icon").performScrollTo().performClick()
            compose.waitUntil(5_000) { compose.onAllNodesWithText("Apply crop").fetchSemanticsNodes().size == 1 }
            compose.onNodeWithText("Zoom 50%").assertExists()
            compose.onNodeWithContentDescription("Zoom").performSemanticsAction(SemanticsActions.SetProgress) { it(1f) }
            compose.onNodeWithText("Zoom 200%").assertExists()
            compose.onNodeWithContentDescription("Icon crop preview").performTouchInput {
                swipe(Offset(width * 0.9f, center.y), Offset(width * 0.1f, center.y), 400)
            }
            compose.onNodeWithText("Apply crop").performClick()
            compose.waitUntil(5_000) { compose.onAllNodesWithText("Replace icon").fetchSemanticsNodes().size == 1 }
            compose.onNodeWithContentDescription("Outline opacity · 100%").performScrollTo()
                .performSemanticsAction(SemanticsActions.SetProgress) { it(0.4f) }
            compose.onNodeWithText("Save").performClick()
            assertTrue(file.delete())
            compose.runOnIdle {
                val layout = newTouchPreset("Custom", touch)
                val imported = importTouchPreset(exportTouchPreset(layout))!!
                val backup = decodeSettingsBackup(encodeSettingsBackup(AppSettings(androidTouch = imported.controls)).inputStream())
                val saved = backup.androidTouch.buttonAppearances.getValue("RT")
                assertEquals(0.4f, saved.outlineOpacity, 0.001f)
                assertFalse(saved.fullSizeIcon)
                val icon = saved.customIcon!!
                val decoded = decodeTouchButtonImage(icon)!!
                try {
                    assertEquals(384, decoded.width)
                    assertEquals(decoded.width, decoded.height)
                    assertEquals(Color.BLUE, decoded.getPixel(8, 64))
                    assertEquals(Color.BLUE, decoded.getPixel(120, 64))
                } finally {
                    decoded.recycle()
                }
            }
            compose.onNodeWithText("RT").performScrollTo().performClick()
            compose.onNodeWithText("Crop icon").performScrollTo().performClick()
            compose.onNodeWithText("Apply crop").assertIsDisplayed()
            compose.onNodeWithContentDescription("Icon crop preview").performTouchInput {
                down(0, center - Offset(width * 0.1f, 0f))
                down(1, center + Offset(width * 0.1f, 0f))
                updatePointerTo(0, center - Offset(width * 0.3f, 0f))
                updatePointerTo(1, center + Offset(width * 0.3f, 0f))
                move()
                up(0)
                up(1)
            }
            compose.onNodeWithText("Zoom 100%").assertDoesNotExist()
            compose.onNodeWithText("Reset").performScrollTo().performClick()
            compose.onNodeWithText("Zoom 100%").assertExists()
            androidx.test.espresso.Espresso.pressBack()
            compose.onNodeWithText("Apply crop").assertDoesNotExist()
            compose.onNodeWithText("Use text").performScrollTo().performClick()
            compose.onNodeWithText("Save").performClick()
            compose.runOnIdle { assertEquals(TouchButtonAppearance(outlineOpacity = 0.4f), touch.buttonAppearances["RT"]) }
            compose.onNodeWithText("RT").performScrollTo().performClick()
            compose.onNodeWithText("Reset this button").performScrollTo().performClick()
            compose.onNodeWithText("Save").performClick()
            compose.runOnIdle { assertFalse(touch.buttonAppearances.containsKey("RT")) }
        } finally {
            file.delete()
        }
    }

    @Test fun zoomingOutAddsTransparentPaddingInsteadOfCuttingOffArtwork() {
        val source = Bitmap.createBitmap(64, 64, Bitmap.Config.ARGB_8888)
        source.eraseColor(Color.RED)
        val icon = encodeTouchButtonImage(source, IconCrop(64, 64).transform(0.5f))!!
        source.recycle()
        val decoded = decodeTouchButtonImage(icon)!!
        assertEquals(0, Color.alpha(decoded.getPixel(16, 64)))
        assertEquals(Color.RED, decoded.getPixel(decoded.width / 3, decoded.height / 2))
        decoded.recycle()
    }

    @Test fun svgImportScalesFixedSizeArtworkAndKeepsTransparency() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val file = File.createTempFile("touch-icon", ".svg", context.cacheDir)
        try {
            file.writeText("""<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">
                <circle cx="12" cy="12" r="8" fill="#ff0000"/></svg>""")
            val source = loadTouchButtonImage(context.contentResolver, Uri.fromFile(file))!!
            val icon = encodeTouchButtonImage(source, IconCrop(source.width, source.height))!!
            source.recycle()
            val decoded = decodeTouchButtonImage(icon)!!
            assertEquals(384, decoded.width)
            assertEquals(Color.RED, decoded.getPixel(192, 192))
            assertEquals(0, Color.alpha(decoded.getPixel(0, 0)))
            decoded.recycle()
            file.writeText("""<!DOCTYPE svg><svg xmlns="http://www.w3.org/2000/svg"/>""")
            assertTrue(loadTouchButtonImage(context.contentResolver, Uri.fromFile(file)) == null)
        } finally {
            file.delete()
        }
    }

    @Test fun detailedIconKeepsTransparencyAndFitsPresetBudget() {
        val source = Bitmap.createBitmap(128, 128, Bitmap.Config.ARGB_8888)
        val random = kotlin.random.Random(123)
        for (y in 0 until 128) for (x in 0 until 128) {
            source.setPixel(x, y, Color.rgb(random.nextInt(256), random.nextInt(256), random.nextInt(256)))
        }
        source.setPixels(IntArray(32 * 32), 0, 32, 0, 0, 32, 32)
        val icon = encodeTouchButtonImage(source, IconCrop(128, 128))!!
        source.recycle()
        assertTrue(icon.length <= MAX_ENCODED_ICON_LENGTH)
        val decoded = decodeTouchButtonImage(icon)!!
        assertTrue(decoded.width >= 128)
        assertEquals(0, Color.alpha(decoded.getPixel(0, 0)))
        assertEquals(255, Color.alpha(decoded.getPixel(decoded.width / 2, decoded.height / 2)))
        decoded.recycle()
    }

    @Test fun importedIconMatchesGlyphSizeUnlessFullSizeIsSelected() {
        val source = Bitmap.createBitmap(64, 64, Bitmap.Config.ARGB_8888)
        source.eraseColor(Color.RED)
        val icon = encodeTouchButtonImage(source, IconCrop(64, 64))!!
        source.recycle()
        var appearance by mutableStateOf(
            TouchButtonAppearance(customIcon = icon, fullSizeIcon = false, sizeScale = 1.55f, shape = TouchButtonShape.Circle)
        )
        compose.setContent {
            CompositionLocalProvider(LocalTouchButtonAppearances provides mapOf("A" to appearance)) {
                TouchCapFace("A", false, 72.dp, Modifier.testTag("face"))
            }
        }
        fun capture() = compose.onNodeWithTag("face").captureToImage().asAndroidBitmap()
        var face = capture()
        fun isRed(x: Int, y: Int): Boolean {
            val pixel = face.getPixel(x, y)
            return Color.red(pixel) - Color.green(pixel) > 100
        }
        val redWidth = (0 until face.width).count { isRed(it, face.height / 2) }
        // The same 20sp cap and 1.5 multiplier used by the built-in glyphs.
        assertEquals(30f / (72f * 1.55f), redWidth.toFloat() / face.width, 0.02f)
        val outlined = face
        compose.runOnIdle { appearance = appearance.copy(outlineOpacity = 0f) }
        face = capture()
        assertTrue(isRed(face.width / 2, face.height / 2))
        assertTrue((0 until face.width / 8).any {
            face.getPixel(it, face.height / 2) != outlined.getPixel(it, face.height / 2)
        })
        // An upgraded layout has no size flag. Its image must still cover the face.
        val legacy = OpenNowJson.decodeFromString<TouchButtonAppearance>(
            """{"customIcon":"$icon","sizeScale":1.55,"shape":"Circle"}"""
        )
        compose.runOnIdle { appearance = legacy }
        face = capture()
        assertTrue(isRed(2, face.height / 2))
        assertFalse(isRed(face.width / 10, face.height / 10))
    }

    @Test fun editorSavesOneButtonAndCancelDiscardsTheDraft() {
        var touch by mutableStateOf(AndroidTouchSettings())
        compose.setContent { MaterialTheme { TouchButtonAppearanceEditor(touch) { touch = it } } }
        compose.onNodeWithText("Customize buttons").performClick()
        compose.onNodeWithText("RT").performScrollTo().performClick()
        compose.onNode(hasSetTextAction()).performTextInput("Shoot")
        compose.onNodeWithContentDescription("Shoot").performScrollTo().performClick()
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle {
            assertEquals(TouchButtonAppearance("Shoot", "Shoot"), touch.buttonAppearances["RT"])
            assertFalse(touch.buttonAppearances.containsKey("LT"))
        }
        compose.onNodeWithText("RT · Shoot").performScrollTo().performClick()
        compose.onNode(hasSetTextAction()).performTextReplacement("Discard")
        compose.onNodeWithText("Cancel").performClick()
        compose.runOnIdle { assertEquals("Shoot", touch.buttonAppearances["RT"]?.label) }
        compose.onNodeWithText("RT · Shoot").performScrollTo().performClick()
        compose.onNodeWithText("Reset this button").performScrollTo().performClick()
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle { assertFalse(touch.buttonAppearances.containsKey("RT")) }
    }

    @Test fun individualSizePreviewsSavesAndCancelDiscardsIt() {
        var touch by mutableStateOf(AndroidTouchSettings())
        compose.setContent { MaterialTheme { TouchButtonAppearanceEditor(touch) { touch = it } } }
        compose.onNodeWithText("Customize buttons").performClick()
        compose.onNodeWithText("A").performClick()
        compose.onNodeWithContentDescription("Button size").performScrollTo()
            .performSemanticsAction(SemanticsActions.SetProgress) { it(1.5f) }
        compose.onNodeWithText("Button size: 150%").assertExists()
        compose.onNodeWithContentDescription("Button opacity · 100%").performScrollTo()
            .performSemanticsAction(SemanticsActions.SetProgress) { it(0.25f) }
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle {
            assertEquals(1.5f, touch.buttonAppearances.getValue("A").sizeScale, 0f)
            assertEquals(0.25f, touch.buttonAppearances.getValue("A").opacity, 0.001f)
            assertFalse(touch.buttonAppearances.containsKey("B"))
        }
        compose.onNodeWithText("A").performClick()
        compose.onNodeWithContentDescription("Button size").performScrollTo()
            .performSemanticsAction(SemanticsActions.SetProgress) { it(0.5f) }
        compose.onNodeWithText("Cancel").performClick()
        compose.runOnIdle { assertEquals(1.5f, touch.buttonAppearances.getValue("A").sizeScale, 0f) }
    }

    @Test fun buttonTapOpensEditorWhileDragOnlyMovesAndSizedBoundsFollowTheFace() {
        var selected by mutableStateOf<String?>(null)
        var offset by mutableStateOf(TouchOffset())
        var touch by mutableStateOf(AndroidTouchSettings())
        compose.setContent {
            MaterialTheme {
                CompositionLocalProvider(
                    LocalTouchButtonEdit provides { selected = it },
                    LocalTouchButtonAppearances provides touch.buttonAppearances,
                ) {
                    Box(Modifier.fillMaxSize()) {
                        TouchControlGroup("editable", true, offset.x.dp, offset.y.dp,
                            { x, y -> offset = TouchOffset(x, y) }) {
                            Box(Modifier.testTag("control").editTouchButtonOnTap("A")) {
                                TouchCapFace("A", false, 64.dp)
                            }
                        }
                    }
                }
                selected?.let { button ->
                    TouchButtonAppearanceDialog(button, touch, { touch = it }, { selected = null })
                }
            }
        }
        val originalWidth = compose.onNodeWithTag("control").fetchSemanticsNode().boundsInRoot.width
        // Tap near the drag label too: decoration must not swallow button editing.
        compose.onNodeWithTag("control").performTouchInput { click(Offset(center.x, 12f)) }
        compose.onNodeWithContentDescription("Button size").performScrollTo()
            .performSemanticsAction(SemanticsActions.SetProgress) { it(1.5f) }
        compose.onNodeWithText("Save").performClick()
        val sizedWidth = compose.onNodeWithTag("control").fetchSemanticsNode().boundsInRoot.width
        assertEquals(originalWidth * 1.5f, sizedWidth, 1f)
        compose.onNodeWithTag("control").performTouchInput {
            swipe(center, center + Offset(180f, 100f), durationMillis = 600)
        }
        compose.runOnIdle { assertNull(selected); assertTrue(offset.x > 0f) }
        compose.onNodeWithTag("control").performTouchInput { click() }
        compose.onNodeWithContentDescription("Button size").assertExists()
    }

    @Test fun keyboardButtonCanBeResizedThenRemovedFromItsEditor() {
        val button = newKeyboardOverlayButton("letter_e")!!
        var touch by mutableStateOf(AndroidTouchSettings().withKeyboardButtonAdded(button))
        compose.setContent { MaterialTheme { TouchButtonAppearanceEditor(touch) { touch = it } } }
        compose.onNodeWithText("Customize buttons").performClick()
        compose.onNodeWithText("E").performScrollTo().performClick()
        compose.onNodeWithContentDescription("Aiming on button drag").performScrollTo()
            .assertIsOff().performClick().assertIsOn()
        compose.onNodeWithContentDescription("Button size").performScrollTo()
            .performSemanticsAction(SemanticsActions.SetProgress) { it(0.5f) }
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle {
            val appearance = touch.buttonAppearances.getValue(button.appearanceKey())
            assertEquals(0.5f, appearance.sizeScale, 0f)
            assertEquals(true, appearance.aimOnDrag)
        }
        compose.onNodeWithText("E").performScrollTo().performClick()
        compose.onNodeWithText("Remove button").performScrollTo().performClick()
        compose.runOnIdle {
            assertFalse(touch.keyboardButtons.any { it.id == button.id })
            assertFalse(touch.buttonAppearances.containsKey(button.appearanceKey()))
        }
    }

    @Test fun stickTapEditsDragMovesAndRemoveHidesIt() {
        var visible by mutableStateOf(true)
        var editing by mutableStateOf(false)
        var scale by mutableStateOf(1f)
        var offset by mutableStateOf(TouchOffset())
        compose.setContent {
            MaterialTheme {
                Box(Modifier.fillMaxSize()) {
                    if (visible) TouchControlGroup("WASD", true, offset.x.dp, offset.y.dp,
                        { x, y -> offset = TouchOffset(x, y) }, onEdit = { editing = true }) {
                        Box(Modifier.size(100.dp * scale).testTag("stick")) { Text("WASD") }
                    }
                }
                if (editing) TouchStickSizeDialog(scale, { value, _ -> scale = value },
                    onRemove = { visible = false; editing = false }, onDismiss = { editing = false })
            }
        }
        compose.onNodeWithTag("stick", useUnmergedTree = true).performTouchInput { swipe(center, center + Offset(100f, 60f), 600) }
        compose.runOnIdle { assertFalse(editing); assertTrue(offset.x > 0f) }
        compose.onNodeWithTag("stick", useUnmergedTree = true).performTouchInput { click() }
        compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsActions.SetProgress)).performSemanticsAction(SemanticsActions.SetProgress) { it(1.5f) }
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle { assertEquals(1.5f, scale, 0f) }
        compose.onNodeWithTag("stick", useUnmergedTree = true).performTouchInput { click() }
        compose.onNodeWithText("Remove button").performClick()
        compose.onNodeWithTag("stick", useUnmergedTree = true).assertDoesNotExist()
    }

    @Test fun aControlCanBeDraggedAcrossTheScreenAndBack() {
        var offset by mutableStateOf(TouchOffset())
        compose.setContent {
            CompositionLocalProvider(LocalDensity provides Density(1f)) {
                MaterialTheme {
                    Box(Modifier.fillMaxSize().testTag("viewport")) {
                        TouchControlGroup("test-button", true, offset.x.dp, offset.y.dp,
                            { x, y -> offset = TouchOffset(x, y) }) {
                            Box(Modifier.size(80.dp).testTag("control")) { Text("LT") }
                        }
                    }
                }
            }
        }
        val width = compose.onNodeWithTag("viewport").fetchSemanticsNode().boundsInRoot.width
        compose.onNodeWithTag("control").performTouchInput {
            swipe(center, Offset(width - 100f, center.y), durationMillis = 600)
        }
        compose.runOnIdle { assertTrue("Cross-screen offset was ${offset.x}", offset.x > 280f) }
        val position = compose.onNodeWithTag("control").fetchSemanticsNode().boundsInRoot.left
        compose.onNodeWithTag("control").performTouchInput {
            swipe(center, Offset(40f - position, center.y), durationMillis = 600)
        }
        compose.runOnIdle { assertTrue("Return offset was ${offset.x}", offset.x < 100f) }
    }
}
