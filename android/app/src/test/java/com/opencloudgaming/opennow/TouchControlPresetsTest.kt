package com.opencloudgaming.opennow

import kotlinx.serialization.encodeToString
import org.junit.Assert.*
import org.junit.Test

class TouchControlPresetsTest {
    @Test fun presetsPersistEveryControlOptionAndLoadWithoutChangingInputMode() {
        val controls = AndroidTouchSettings(
            aimMode = TouchAimMode.LockZone,
            buttonAppearances = mapOf("RT" to TouchButtonAppearance("Light", "Flashlight", TouchButtonShape.Square, true)),
            touchSkinTint = ControllerThemeRgb(10, 20, 30),
        ).withOffset("aimzone_landscape", -170f, 20f).withOffset("aimzone_portrait", 15f, -80f)
        val preset = newTouchPreset("My game", controls)
        val settings = AppSettings(touchControlPresets = listOf(preset))
        val restored = OpenNowJson.decodeFromString<AppSettings>(OpenNowJson.encodeToString(settings)).normalizedForAndroid()
        assertEquals(listOf(preset), restored.touchControlPresets)
        val current = AndroidTouchSettings(
            enabled = false,
            nativeTouchMode = NativeTouchMode.Off,
            mousePad = false,
            mouseButtonDragEnabled = true,
        )
        val loaded = current.applyingTouchPreset(restored.touchControlPresets.single())
        assertEquals(controls.buttonAppearances, loaded.buttonAppearances)
        assertEquals(controls.offsets, loaded.offsets)
        assertEquals(controls.touchSkinTint, loaded.touchSkinTint)
        assertFalse(loaded.enabled)
        assertFalse(loaded.mousePad)
        assertTrue(loaded.mouseButtonDragEnabled)
        assertEquals(NativeTouchMode.Off, loaded.nativeTouchMode)
    }

    @Test fun confirmedKeyboardImportsActivateTheAuthoredLayoutAndKeepLocalInputPreferences() {
        val jump = KeyboardOverlayButton("jump", "space")
        val controls = AndroidTouchSettings(keyboardModeEnabled = true, keyboardButtons = listOf(jump))
            .withOffset("${jump.positionKey()}_landscape", -105f, -85f)
        val source = newTouchPreset("Keyboard", controls)
        val current = AndroidTouchSettings(mouseDirectClick = true, mouseButtonDragEnabled = true, mousePad = false)
        val expected = current.copy(keyboardModeEnabled = true, keyboardButtons = controls.keyboardButtons,
            offsets = controls.offsets).normalizedTouchControls()

        for (preset in listOf(
            importTouchPreset(exportTouchPreset(source), fromFile = true)!!,
            importTouchPreset(source.shareText().text)!!,
            importCommunityPreset(publicTouchPresetJson(source))!!,
        )) {
            val updated = AppSettings(androidTouch = current).importingTouchPreset(preset)
            assertEquals(listOf(preset), updated.touchControlPresets)
            assertEquals(expected, updated.androidTouch)
            assertEquals(expected, current.applyingTouchPreset(updated.touchControlPresets.single()))
        }
    }

    @Test fun controllerImportsAndGamepadOnlyScreensOnlyAddToLibrary() {
        val initial = AppSettings(androidTouch = AndroidTouchSettings(opacity = 0.7f))
        val controller = newTouchPreset("Controller", AndroidTouchSettings())
        val keyboard = newTouchPreset("Keyboard", AndroidTouchSettings(keyboardModeEnabled = true))
        assertTrue(controller.controls.keyboardButtons.isNotEmpty())
        assertEquals(initial.copy(touchControlPresets = listOf(controller)), initial.importingTouchPreset(controller))
        assertEquals(initial.copy(touchControlPresets = listOf(keyboard)),
            initial.importingTouchPreset(keyboard, gamepadOnly = true))
        val full = initial.copy(touchControlPresets = List(MAX_TOUCH_PRESETS) { controller.copy(id = it.toString()) })
        assertEquals(full, full.importingTouchPreset(keyboard))
    }

    @Test fun switchingSavedPresetsRestoresEachKeyboardLayout() {
        val endfieldF1 = KeyboardOverlayButton("endfield_f1", "function_f1", layoutIndex = 7)
        val endfieldF2 = KeyboardOverlayButton("endfield_f2", "function_f2", layoutIndex = 8)
        val wutheringF1 = KeyboardOverlayButton("wuthering_f1", "function_f1", layoutIndex = 7)
        val endfield = AndroidTouchSettings(keyboardButtons = listOf(endfieldF1, endfieldF2))
            .withOffset("${endfieldF1.positionKey()}_landscape", -280f, -190f)
            .withOffset("${endfieldF2.positionKey()}_landscape", -180f, -190f)
            .withOffset("${endfieldF2.positionKey()}_portrait", -90f, -270f)
            .withButtonAppearance(endfieldF2.appearanceKey(), TouchButtonAppearance(sizeScale = 0.8f))
        val wuthering = AndroidTouchSettings(keyboardButtons = listOf(wutheringF1))
            .withOffset("${wutheringF1.positionKey()}_landscape", -60f, -140f)
        val settings = AppSettings(touchControlPresets = listOf(
            newTouchPreset("Endfield", endfield),
            newTouchPreset("Wuthering Waves", wuthering),
        ))
        val restored = OpenNowJson.decodeFromString<AppSettings>(OpenNowJson.encodeToString(settings)).normalizedForAndroid()
        val (endfieldPreset, wutheringPreset) = restored.touchControlPresets
        assertEquals(endfield.keyboardButtons, endfieldPreset.controls.keyboardButtons)
        assertEquals(wuthering.keyboardButtons, wutheringPreset.controls.keyboardButtons)
        val current = wuthering.copy(keyboardModeEnabled = true)

        val first = current.applyingTouchPreset(endfieldPreset).normalizedTouchControls()
        val second = first.applyingTouchPreset(wutheringPreset).normalizedTouchControls()
        val returned = second.applyingTouchPreset(endfieldPreset).normalizedTouchControls()

        assertEquals(endfieldPreset.controls.copy(keyboardModeEnabled = true), first)
        assertEquals(wutheringPreset.controls.copy(keyboardModeEnabled = true), second)
        assertEquals(first, returned)
    }

    @Test fun sharedPresetRoundTripsAndGetsANewLibraryIdentity() {
        val preset = newTouchPreset("Game", AndroidTouchSettings().withButtonAppearance("extra1",
            TouchButtonAppearance("Radio", "Communicator", TouchButtonShape.Trigger, true)))
        val imported = importTouchPreset(exportTouchPreset(preset))!!
        assertEquals(preset.name, imported.name)
        assertEquals(preset.controls, imported.controls)
        assertNotEquals(preset.id, imported.id)
    }

    @Test fun gamepadStarterKeepsExistingKeyboardMappingsAndPositions() {
        val button = KeyboardOverlayButton("my_f1", "function_f1", layoutIndex = 7)
        val positionKey = "${button.positionKey()}_landscape"
        val appearance = TouchButtonAppearance(sizeScale = 0.8f)
        val current = AndroidTouchSettings(keyboardModeEnabled = true, keyboardButtons = listOf(button))
            .withOffset(positionKey, -105f, -85f)
            .withOffset("keyboard_stick_landscape", 24f, -36f)
            .withButtonAppearance(button.appearanceKey(), appearance)

        val applied = current.applyingGamepadStarter(builtinTouchPresets().first { it.id == "playstation" })

        assertTrue(applied.keyboardModeEnabled)
        assertEquals(listOf(button), applied.keyboardButtons)
        assertEquals(current.getOffset(positionKey), applied.getOffset(positionKey))
        assertEquals(current.getOffset("keyboard_stick_landscape"), applied.getOffset("keyboard_stick_landscape"))
        assertEquals(appearance, applied.buttonAppearances[button.appearanceKey()])
        assertEquals("×", applied.buttonAppearances["A"]?.label)
    }

    @Test fun yamlExportKeepsCustomStylingPositionsVisibilityAndCombos() {
        val controls = AndroidTouchSettings(
            opacity = 0.63f,
            scale = 1.2f,
            extraButtonScale = 1.35f,
            visibleControlGroups = setOf(
                TouchControlGroup.LeftStick,
                TouchControlGroup.RightStick,
                TouchControlGroup.ShoulderButtons,
            ),
            touchControllerStyle = TouchControllerStyle.Neon,
            touchSkinTint = ControllerThemeRgb(12, 34, 56),
            touchButtonLabels = false,
            buttonAppearances = mapOf(
                "extra1" to TouchButtonAppearance(
                    label = "Drift",
                    icon = "Handbrake",
                    shape = TouchButtonShape.Diamond,
                    toggle = true,
                    sizeScale = 1.4f,
                ),
            ),
        ).withOffset("extra1_landscape", 123f, -45f).withExtraButtonCombo(
            0,
            listOf(TouchExtraButtonAction.A, TouchExtraButtonAction.RightBumper, TouchExtraButtonAction.KeyboardD),
        )

        val yaml = exportTouchPreset(newTouchPreset("Styled layout", controls))
        val restored = importTouchPreset(yaml)!!.controls

        assertEquals(controls.normalizedPresetControls(), restored)
        assertTrue("touchControllerStyle: Neon" in yaml)
        assertTrue("extra1_landscape:" in yaml)
        assertTrue("buttonAppearances:" in yaml)
        assertTrue("extraButtonCombos:" in yaml)
    }

    @Test fun invalidImportsAreRejectedAndValidValuesAreNormalized() {
        assertNull(importTouchPreset("{}"))
        assertNull(importTouchPreset("not json"))
        assertNull(importTouchPreset(" ".repeat(MAX_TOUCH_PRESET_CODE + 1)))
        val code = exportTouchPreset(newTouchPreset("Game", AndroidTouchSettings()))
        assertNull(importTouchPreset(code.replace("version: 1", "version: 2")))
        assertNull(importTouchPreset(code.replace("opennow-touch", "another-format")))
        val imported = importTouchPreset(code.replace("aimZoneScale: 1.0", "aimZoneScale: 999"))!!
        assertEquals(1.5f, imported.controls.aimZoneScale)
    }

    @Test fun oldSettingsStartWithoutPresetsAndBuiltinsHaveExpectedLabels() {
        assertTrue(OpenNowJson.decodeFromString<AppSettings>("{}").touchControlPresets.isEmpty())
        val presets = builtinTouchPresets()
        assertTrue(presets.first().controls.buttonAppearances.isEmpty())
        val playstation = presets.first { it.id == "playstation" }
        assertEquals("×", playstation.controls.buttonAppearances["A"]?.label)
        assertEquals("L2", playstation.controls.buttonAppearances["LT"]?.label)
        assertEquals(
            setOf(TouchPresetGenre.Racing, TouchPresetGenre.Survival, TouchPresetGenre.Horror, TouchPresetGenre.Action),
            presets.map { it.genre }.filterNot { it == TouchPresetGenre.Custom }.toSet(),
        )
        assertTrue(presets.filter { it.id !in setOf("xbox", "playstation") }
            .all { it.controls.extraButtonActions.size == TOUCH_EXTRA_BUTTON_COUNT })
    }

    @Test fun momentaryAndToggleButtonsReleaseOnCancellation() {
        val held = TouchButtonPressState(false)
        assertTrue(held.down())
        assertFalse(held.up())
        val toggle = TouchButtonPressState(true)
        assertTrue(toggle.down())
        assertTrue(toggle.up())
        assertFalse(toggle.down())
        assertFalse(toggle.up())
        assertTrue(toggle.down())
        assertFalse(toggle.cancel())
        assertTrue(toggle.down())
        assertFalse(toggle.cancel())
        assertFalse(TouchButtonPressState(true).up())
    }

    @Test fun normalizingLibraryBoundsNamesAndCountAndRemovesDuplicateIds() {
        val preset = newTouchPreset("Game", AndroidTouchSettings())
        val settings = AppSettings(touchControlPresets = List(50) { preset.copy(id = "$it", name = "x".repeat(100)) })
            .normalizedForAndroid()
        assertEquals(MAX_TOUCH_PRESETS, settings.touchControlPresets.size)
        assertTrue(settings.touchControlPresets.all { it.name.length == 64 })
        assertEquals(1, AppSettings(touchControlPresets = listOf(preset, preset)).normalizedForAndroid().touchControlPresets.size)
    }
}
