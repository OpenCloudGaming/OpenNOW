package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test

class GameTouchLayoutsTest {
    private val firstGame = GameInfo(id = "42", uuid = "game-uuid", title = "Example")
    private val secondGame = GameInfo(id = "9", title = firstGame.title)
    private val firstKey = firstGame.touchLayoutKey()!!
    private val secondKey = secondGame.touchLayoutKey()!!

    @Test fun layoutsAreIndependentAndSelectionsSurviveBackup() {
        val initial = AppSettings(androidTouch = AndroidTouchSettings(opacity = 0.72f))
        val first = initial.createGameTouchLayout(firstKey, "  Racing  ")
        val racing = first.gameTouchLayouts.getValue(firstKey).selected!!
        val withRacingEdit = first.updateTouchLayout(firstKey, racing.id) { it.copy(opacity = 0.54f) }
        val withSecondLayout = withRacingEdit.createGameTouchLayout(firstKey, "Menus")
        val menus = withSecondLayout.gameTouchLayouts.getValue(firstKey).selected!!
        assertEquals("Racing", racing.name)
        assertEquals(0.54f, menus.controls.opacity)
        assertNotEquals(racing.id, menus.id)

        val settings = withSecondLayout
            .updateTouchLayout(firstKey, menus.id) { it.copy(opacity = 0.29f) }
            .createGameTouchLayout(secondKey, "Racing")
            .selectGameTouchLayout(firstKey, racing.id)
        val restored = decodeSettingsBackup(encodeSettingsBackup(settings).inputStream())
        assertEquals(racing.id, restored.gameTouchLayouts.getValue(firstKey).selected?.id)
        assertEquals(0.54f, restored.gameTouchLayouts.getValue(firstKey).selected?.controls?.opacity)
        assertEquals(0.29f, restored.gameTouchLayouts.getValue(firstKey).layouts.last().controls.opacity)
        assertEquals(0.72f, restored.gameTouchLayouts.getValue(secondKey).selected?.controls?.opacity)
        assertEquals(0.72f, restored.androidTouch.opacity)
        assertEquals(firstKey, firstGame.copy(launchAppId = "123", selectedVariantIndex = 2).touchLayoutKey())
    }

    @Test fun delayedEditorSaveTargetsItsOriginalLayoutAndDeletedLayoutsCannotOverwriteDefault() {
        val initial = AppSettings().createGameTouchLayout(firstKey, "First")
        val first = initial.gameTouchLayouts.getValue(firstKey).selected!!
        val switched = initial.createGameTouchLayout(firstKey, "Second")
        val second = switched.gameTouchLayouts.getValue(firstKey).selected!!
        val edited = switched.updateTouchLayout(firstKey, first.id) {
            it.withOffset("face_landscape", 12f, 23f)
        }
        val profile = edited.gameTouchLayouts.getValue(firstKey)
        assertEquals(second, profile.selected)
        assertEquals(TouchOffset(12f, 23f), profile.layouts.first().controls.getOffset("face_landscape"))
        val deleted = edited.deleteGameTouchLayout(firstKey, second.id)
        assertNull(deleted.gameTouchLayouts.getValue(firstKey).selected)
        assertEquals(deleted, deleted.updateTouchLayout(firstKey, second.id) { it.copy(scale = 1.2f) })
        assertEquals(deleted.androidTouch, deleted.touchSettingsFor(null))
    }

    @Test fun keyboardButtonsAndAppearanceAreLocalWhileInputModeRemainsGlobal() {
        val initial = AppSettings().createGameTouchLayout(firstKey, "Keyboard")
        val layout = initial.gameTouchLayouts.getValue(firstKey).selected!!
        val button = KeyboardOverlayButton(id = "custom", actionId = "letter_d")
        val edited = initial.updateTouchLayout(firstKey, layout.id) {
            it.withKeyboardButtonAdded(button)
                .withOffset("${button.positionKey()}_portrait", 10f, 20f)
                .withButtonAppearance(button.appearanceKey(), TouchButtonAppearance(label = "Custom"))
        }
        val global = edited.androidTouch.copy(keyboardModeEnabled = true, mouseButtonDragEnabled = true)
        val settings = edited.copy(androidTouch = global)
        val active = settings.touchSettingsFor(settings.gameTouchLayouts.getValue(firstKey).selected)
        assertEquals(true, active.keyboardModeEnabled)
        assertEquals(true, active.mouseButtonDragEnabled)
        assertEquals("Custom", active.buttonAppearances[button.appearanceKey()]?.label)
        assertEquals(TouchOffset(10f, 20f), active.getOffset("${button.positionKey()}_portrait"))
        assertEquals(true, active.keyboardButtons.any { it.id == button.id })
        assertEquals(false, global.keyboardButtons.any { it.id == button.id })
    }

    @Test fun settingsWithoutGameLayoutsKeepTheirExistingDefault() {
        val restored = loadAndroidSettings("""{"androidTouch":{"opacity":0.4}}""", playStoreRelease = false)
        assertEquals(0.4f, restored.touchSettingsFor(restored.gameTouchLayouts[firstKey]?.selected).opacity)
        assertEquals(emptyMap<String, GameTouchLayouts>(), restored.gameTouchLayouts)
    }

    @Test fun keyboardImportsTargetTheActiveLayoutAndRetainTheirModeWhenShared() {
        val initial = AppSettings(androidTouch = AndroidTouchSettings(mouseButtonDragEnabled = true))
            .createGameTouchLayout(firstKey, "Active")
        val jump = KeyboardOverlayButton("jump", "space")
        val preset = newTouchPreset("KB", AndroidTouchSettings(keyboardModeEnabled = true, keyboardButtons = listOf(jump)))
        val updated = initial.importingTouchPreset(preset, firstKey)
        val active = updated.gameTouchLayouts.getValue(firstKey).selected!!
        assertEquals(initial.androidTouch.copy(keyboardModeEnabled = true), updated.androidTouch)
        assertEquals(preset.controls.keyboardButtons, updated.touchSettingsFor(active).keyboardButtons)
        assertEquals(true, updated.touchSettingsFor(active).mouseButtonDragEnabled)

        val shared = importTouchPreset(active.shareCode().text)!!
        assertEquals(true, shared.controls.keyboardModeEnabled)
        assertEquals(false, shared.controls.mouseButtonDragEnabled)
        val other = AppSettings().addGameTouchLayout(secondKey, shared.name, shared.controls)
        assertEquals(true, other.androidTouch.keyboardModeEnabled)
        val xbox = AppSettings().addGameTouchLayout("${XBOX_GAME_PREFIX}42", shared.name, shared.controls)
        assertEquals(false, xbox.androidTouch.keyboardModeEnabled)
    }

    @Test fun aSharedLayoutKeepsItsButtonsAndPositionsWhenImportedForAnotherGame() {
        val source = AppSettings(androidTouch = AndroidTouchSettings(mouseButtonDragEnabled = true))
            .createGameTouchLayout(firstKey, "Menus")
        val layout = source.gameTouchLayouts.getValue(firstKey).selected!!
        val edited = source.updateTouchLayout(firstKey, layout.id) {
            it.withGeneratedHud(listOf(GeneratedHudButton("Jump", "space", 0.85f, 0.65f)))
        }
        val shared = edited.gameTouchLayouts.getValue(firstKey).selected!!
        val imported = importTouchPreset(shared.shareCode().text)!!
        val settings = edited.addGameTouchLayout(secondKey, imported.name, imported.controls)
        val saved = settings.gameTouchLayouts.getValue(secondKey).selected!!

        assertNotEquals(shared.id, saved.id)
        assertEquals(shared, settings.gameTouchLayouts.getValue(firstKey).selected)
        assertEquals("Menus", saved.name)
        assertEquals(shared.controls.keyboardButtons, saved.controls.keyboardButtons)
        assertEquals(shared.controls.buttonAppearances, saved.controls.buttonAppearances)
        assertEquals(false, imported.controls.mouseButtonDragEnabled)
        assertEquals(true, settings.touchSettingsFor(saved).mouseButtonDragEnabled)
        val restored = decodeSettingsBackup(encodeSettingsBackup(settings).inputStream())
        assertEquals(settings.gameTouchLayouts, restored.gameTouchLayouts)
    }

    @Test fun generatedHudRejectsInvalidBindingsAndUsesEditableScaledPositions() {
        val hud = parseGeneratedHud("""
            [
              {"label":"Jump","actionId":"space","x":0.75,"y":0.5},
              {"label":"Duplicate","actionId":"letter_a","x":0.75,"y":0.5},
              {"label":"Bad binding","actionId":"launch_program","x":0.1,"y":0.1},
              {"label":"Out of bounds","actionId":"letter_b","x":1.1,"y":0.3}
            ]
        """.trimIndent())
        val buttons = AndroidTouchSettings().withGeneratedHud(hud).normalizedTouchControls().keyboardButtons
        val button = buttons.single()
        assertEquals("space", button.actionId)
        assertEquals(TouchOffset(0.75f, 0.5f), button.relativePosition)
        assertEquals(TouchOffset(-200f, -200f), keyboardButtonViewportOffset(
            button.layoutIndex, 50f, 48f, 848f, 448f, relativePosition = button.relativePosition,
        ))
        val edited = TouchOffset(-7f, -80f)
        assertEquals(edited, keyboardButtonViewportOffset(
            button.layoutIndex, 50f, 48f, 848f, 448f, storedOffset = edited, relativePosition = button.relativePosition,
        ))
    }
}
