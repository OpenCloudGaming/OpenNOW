package com.opencloudgaming.opennow

import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import org.junit.Assert.*
import org.junit.Test

class RecordingSettingsTest {
    @Test fun xboxUsesSharedRecordingOptionsWithoutInheritingNvidiaTransportSettings() {
        val saved = StreamSettings(
            resolution = "3840x2160", fps = 120, hdrEnabled = true, microphoneMode = MicrophoneMode.VoiceActivity,
            recordingCameraEnabled = true, recordingMicrophoneEnabled = true, recordingBitrateMbps = 14,
            recordingFps = 30, recordingSharpeningEnabled = true, recordingSharpeningAmount = 0.7f,
        )
        val xbox = StreamSettings(resolution = "1280x720", maxBitrateMbps = 20)
        val state = OpenNowUiState(settings = AppSettings(stream = saved, recordingDirectoryUri = "folder"))
        val partner = PartnerPresentation(
            active = true, configuredStreamSettings = xbox,
            account = SavedAccount(userId = "x", displayName = "Xbox", providerCode = XBOX_PROVIDER_CODE),
        )
        val screen = state.withPartnerPresentation(partner)
        assertEquals("folder", screen.settings.recordingDirectoryUri)
        assertEquals(xbox.copy(
            recordingCameraEnabled = true, recordingMicrophoneEnabled = true, recordingBitrateMbps = 14,
            recordingFps = 30, recordingSharpeningEnabled = true, recordingSharpeningAmount = 0.7f,
        ), screen.settings.stream)
        assertEquals(saved, state.settings.stream)
        assertEquals(xbox, state.withPartnerPresentation(partner.copy(
            account = partner.account!!.copy(providerCode = BOOSTEROID_PROVIDER_CODE),
        )).settings.stream)
    }

    @Test fun existingSettingsKeepPersonalInputsOff() {
        val restored = Json.decodeFromString<StreamSettings>("{}")
        assertFalse(restored.recordingMicrophoneEnabled)
        assertFalse(restored.recordingCameraEnabled)
    }

    @Test fun optionsPersistIndependentlyAndSurvivePresetChanges() {
        for (mic in listOf(false, true)) for (camera in listOf(false, true)) {
            val original = StreamSettings(recordingMicrophoneEnabled = mic, recordingCameraEnabled = camera)
            val restored = Json.decodeFromString<StreamSettings>(Json.encodeToString(original))
            val preset = StreamSettings().withUserStreamOptionsFrom(restored)
            assertEquals(mic, preset.recordingMicrophoneEnabled)
            assertEquals(camera, preset.recordingCameraEnabled)
            assertEquals(MicrophoneMode.Disabled, preset.microphoneMode)
        }
    }
}
