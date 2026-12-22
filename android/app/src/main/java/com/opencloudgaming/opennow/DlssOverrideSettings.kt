package com.opencloudgaming.opennow

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import kotlin.math.roundToInt

@Composable
internal fun DlssOverrideSettings(
    overrides: DlssOverrides,
    subscription: SubscriptionInfo?,
    fallbackMembershipTier: String?,
    onChange: ((DlssOverrides) -> DlssOverrides) -> Unit,
) {
    val entitlements = fallbackMembershipTier?.let { subscription?.availableDlssOverrides(it) }
    if (entitlements == null) {
        val status = when {
            fallbackMembershipTier == null -> R.string.settings_dlss_sign_in
            subscription == null -> R.string.settings_dlss_waiting
            subscription.dlssOverrideEntitlements == null -> R.string.settings_dlss_membership_unknown
            else -> R.string.settings_dlss_unavailable
        }
        DlssSettingsHint(stringResource(status))
        return
    }

    if (entitlements.superResolution) {
        DlssSettingsHeading(stringResource(R.string.settings_dlss_super_resolution))
        DlssModelPicker(DlssOverrides.superResolutionModels, overrides.srModel) { model ->
            onChange { it.copy(srModel = model) }
        }
        val modes = DlssSuperResolutionMode.entries.associateWith { stringResource(it.labelRes) }
        val selectedMode = overrides.superResolutionMode
        ChoiceMenuRow(
            label = stringResource(R.string.settings_dlss_upscaling_mode),
            options = modes.map { (mode, label) -> ChoiceMenuOption(mode.name, label) },
            selectedLabel = modes.getValue(selectedMode),
            selectedValue = selectedMode.name,
        ) { mode ->
            onChange { it.withSuperResolutionMode(DlssSuperResolutionMode.valueOf(mode)) }
        }
        if (selectedMode == DlssSuperResolutionMode.Custom) {
            val range = DlssOverrides.customScaleRange
            NumberSlider(
                label = stringResource(R.string.settings_dlss_input_resolution),
                value = overrides.srScale.toFloat(),
                min = range.first.toFloat(),
                max = range.last.toFloat(),
                step = 1f,
                valueFormatter = { "${it.roundToInt()}%" },
            ) { scale ->
                onChange { it.copy(srScale = scale.roundToInt()) }
            }
        }
    }

    if (entitlements.frameGeneration) {
        if (entitlements.superResolution) HorizontalDivider()
        DlssSettingsHeading(stringResource(R.string.settings_dlss_frame_generation))
        DlssModelPicker(DlssOverrides.frameGenerationModels, overrides.fgModel) { model ->
            onChange { it.copy(fgModel = model) }
        }
        val multipliers = entitlements.dynamicMultipliers
        if (multipliers.isEmpty()) {
            DlssSettingsHint(stringResource(R.string.settings_dlss_dynamic_unavailable))
        } else {
            SettingSwitch(
                label = stringResource(R.string.settings_dlss_dynamic_frame_generation),
                checked = overrides.usesDynamicFrameGeneration,
            ) { enabled ->
                onChange { it.withDynamicFrameGeneration(multipliers.first().takeIf { enabled }) }
            }
            if (overrides.usesDynamicFrameGeneration) {
                val selected = overrides.fgMultiplier.takeIf { it in multipliers } ?: multipliers.first()
                ChoiceMenuRow(
                    label = stringResource(R.string.settings_dlss_max_frame_multiplier),
                    options = multipliers.map { ChoiceMenuOption(it.toString(), stringResource(R.string.settings_dlss_multiplier, it)) },
                    selectedLabel = stringResource(R.string.settings_dlss_multiplier, selected),
                    selectedValue = selected.toString(),
                ) { multiplier ->
                    onChange { it.copy(fgMultiplier = multiplier.toInt()) }
                }
            }
        }
    }

    if (entitlements.rayReconstruction) {
        if (entitlements.superResolution || entitlements.frameGeneration) HorizontalDivider()
        DlssSettingsHeading(stringResource(R.string.settings_dlss_ray_reconstruction))
        DlssModelPicker(DlssOverrides.rayReconstructionModels, overrides.rrModel) { model ->
            onChange { it.copy(rrModel = model) }
        }
    }

    DlssSettingsHint(stringResource(R.string.settings_dlss_next_session))
    SettingsOutlinedButton(
        onClick = { onChange { DlssOverrides() } },
        modifier = Modifier.fillMaxWidth(),
        enabled = overrides != DlssOverrides(),
    ) {
        Text(stringResource(R.string.settings_dlss_reset))
    }
}

@Composable
private fun DlssModelPicker(models: List<Int>, selected: Int, onSelect: (Int) -> Unit) {
    val options = models.map { model ->
        val label = if (model == 0) stringResource(R.string.settings_dlss_in_game) else dlssModelLabel(model)
        ChoiceMenuOption(model.toString(), label)
    }
    ChoiceMenuRow(
        label = stringResource(R.string.settings_dlss_model_preset),
        options = options,
        selectedLabel = options.first { it.value == selected.toString() }.label,
        selectedValue = selected.toString(),
    ) { onSelect(it.toInt()) }
}

@Composable
internal fun dlssModelLabel(model: Int, compact: Boolean = false): String = when (model) {
    1 -> stringResource(R.string.stream_preset_recommended)
    in 2..14 -> {
        val letter = ('A' + (model - 2)).toString()
        if (compact) letter else stringResource(R.string.settings_dlss_model_preset_option, letter)
    }
    else -> ""
}

@Composable
private fun DlssSettingsHeading(text: String) {
    Text(text, style = MaterialTheme.typography.titleSmall)
}

@Composable
private fun DlssSettingsHint(text: String) {
    Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

internal val DlssSuperResolutionMode.labelRes: Int
    get() = when (this) {
        DlssSuperResolutionMode.InGame -> R.string.settings_dlss_in_game
        DlssSuperResolutionMode.Dlaa -> R.string.settings_dlss_dlaa
        DlssSuperResolutionMode.Quality -> R.string.settings_section_stream_quality
        DlssSuperResolutionMode.Balanced -> R.string.settings_dlss_balanced
        DlssSuperResolutionMode.Performance -> R.string.settings_dlss_performance
        DlssSuperResolutionMode.UltraPerformance -> R.string.settings_dlss_ultra_performance
        DlssSuperResolutionMode.Custom -> R.string.stream_preset_custom
    }
