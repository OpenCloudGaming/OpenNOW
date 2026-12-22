package com.opencloudgaming.opennow

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import kotlinx.serialization.Serializable

@Serializable
enum class XboxScreenFit(val label: Int, internal val scale: StreamVideoScale) {
    Fit(R.string.xbox_fit_bars, StreamVideoScale.Fit),
    Stretch(R.string.xbox_fit_stretch, StreamVideoScale.Stretch),
    Fill(R.string.xbox_fit_fill, StreamVideoScale.Crop),
    NoMargins(R.string.xbox_fit_no_margins, StreamVideoScale.Stretch),
}

internal fun AppSettings.showXboxGamepad(tv: Boolean, padConnected: Boolean): Boolean =
    !tv && (xboxTouchControls ?: !padConnected)

@Composable
internal fun XboxScreenFitRow(selected: XboxScreenFit, onSelect: (XboxScreenFit) -> Unit) {
    ChoiceMenuRow(
        label = stringResource(R.string.xbox_screen_fit),
        options = XboxScreenFit.entries.map { ChoiceMenuOption(value = it.name, label = stringResource(it.label)) },
        selectedValue = selected.name,
        selectedLabel = stringResource(selected.label),
        onSelect = { onSelect(XboxScreenFit.valueOf(it)) },
    )
}
