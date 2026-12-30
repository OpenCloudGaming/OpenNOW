package com.opencloudgaming.opennow

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material3.Icon
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.controls.ControlDescriptionButton
import com.opencloudgaming.opennow.ui.controls.ControlRow
import com.opencloudgaming.opennow.ui.controls.ControlRowLabels
import com.opencloudgaming.opennow.ui.controls.ControlSection
import com.opencloudgaming.opennow.ui.controls.ControlSliderRow
import com.opencloudgaming.opennow.ui.controls.ControlSwitchRow
import com.opencloudgaming.opennow.ui.controls.controlRowStyle
import com.opencloudgaming.opennow.ui.controls.rememberShowControlDescription
import java.util.Locale
import kotlin.math.roundToInt

@Composable
internal fun SearchableSettingsSection(
    searchQuery: String,
    title: String,
    vararg keywords: String,
    content: @Composable ColumnScope.() -> Unit,
) {
    if (settingsSearchMatches(searchQuery, title, *keywords)) {
        SettingsSection(title, content)
    }
}

private fun settingsSearchMatches(searchQuery: String, vararg terms: String): Boolean {
    val tokens = searchQuery.trim().lowercase(Locale.US).split(Regex("\\s+")).filter { it.isNotBlank() }
    if (tokens.isEmpty()) return true
    val haystack = terms.joinToString(" ").lowercase(Locale.US)
    return tokens.all { token -> token in haystack }
}

@Composable
private fun SettingsSection(title: String, content: @Composable ColumnScope.() -> Unit) {
    ControlSection(title = title, content = content)
}

@Composable
internal fun SettingsSectionText(text: String, heading: Boolean = false) {
    Text(
        text,
        modifier = Modifier.padding(vertical = controlRowStyle().groupedTextPadding),
        style = if (heading) MaterialTheme.typography.titleSmall else MaterialTheme.typography.bodySmall,
        color = if (heading) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

@Composable
internal fun SettingSwitch(
    label: String,
    checked: Boolean,
    enabled: Boolean = true,
    description: String? = null,
    indentLevel: Int = 0,
    onCheckedChange: (Boolean) -> Unit,
) {
    ControlSwitchRow(
        label = label,
        checked = checked,
        onCheckedChange = onCheckedChange,
        description = description,
        enabled = enabled,
        indentLevel = indentLevel,
    )
}

@Composable
internal fun SessionProxyWarningDialog(onCancel: () -> Unit, onEnable: () -> Unit) {
    AlertDialog(
        onDismissRequest = onCancel,
        title = { Text(stringResource(R.string.settings_session_proxy_warning_title), fontWeight = FontWeight.Bold) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(stringResource(R.string.settings_session_proxy_warning_traffic), style = MaterialTheme.typography.bodySmall)
                Text(stringResource(R.string.settings_session_proxy_warning_breakage), style = MaterialTheme.typography.bodySmall)
                Text(stringResource(R.string.settings_session_proxy_warning_trust), style = MaterialTheme.typography.bodySmall)
            }
        },
        confirmButton = {
            Button(onClick = onEnable) {
                Text(stringResource(R.string.settings_session_proxy_warning_enable))
            }
        },
        dismissButton = {
            TextButton(onClick = onCancel) {
                Text(stringResource(R.string.action_cancel))
            }
        },
        containerColor = SettingsPanel,
        titleContentColor = SettingsText,
        textContentColor = SettingsTextMuted,
    )
}

/**
 * Turns a raw slider value into something readable.
 *
 * Every sub-integer slider used to render as `"%.2f"`, so opacity showed `0.75` and card size
 * showed `1.00` — numbers with no stated unit and no obvious meaning. Fractional 0..1 ranges now
 * read as percentages, and anything else gets its unit appended.
 */
internal fun formatSliderValue(
    value: Float,
    min: Float,
    max: Float,
    step: Float,
    unit: String? = null,
    valueFormatter: ((Float) -> String)? = null,
): String {
    valueFormatter?.let { return it(value) }
    val isFraction = step < 1f
    val looksLikeRatio = isFraction && min >= 0f && max <= 2f
    return when {
        looksLikeRatio && unit == null -> "${(value * 100f).roundToInt()}%"
        isFraction -> buildString {
            append("%.2f".format(value))
            unit?.let { append(' ').append(it) }
        }
        else -> buildString {
            append(value.roundToInt())
            unit?.let { append(' ').append(it) }
        }
    }
}

@Composable
internal fun NumberSlider(
    label: String,
    value: Float,
    min: Float,
    max: Float,
    step: Float,
    /** Appended to the value, e.g. "FPS", "ms", "dp". Ignored when [valueFormatter] is supplied. */
    unit: String? = null,
    /** Full control over the readout when neither the percent nor the unit default fits. */
    valueFormatter: ((Float) -> String)? = null,
    description: String? = null,
    descriptionProvider: ((Float) -> String?)? = null,
    enabled: Boolean = true,
    onChange: (Float) -> Unit,
) {
    ControlSliderRow(
        label = label,
        value = value,
        min = min,
        max = max,
        step = step,
        onChange = onChange,
        unit = unit,
        valueFormatter = valueFormatter,
        description = description,
        descriptionProvider = descriptionProvider,
        enabled = enabled,
    )
}

@Composable
internal fun ChoiceRow(
    label: String,
    options: List<String>,
    selected: String,
    description: String? = null,
    activeOutlineColor: Color? = null,
    activeOutlineSecondaryColor: Color? = null,
    enabled: Boolean = true,
    onSelect: (String) -> Unit,
) {
    ChoiceMenuRow(
        label = label,
        options = options.map { ChoiceMenuOption(value = it, label = it) },
        selectedLabel = selected,
        description = description,
        activeOutlineColor = activeOutlineColor,
        activeOutlineSecondaryColor = activeOutlineSecondaryColor,
        enabled = enabled,
        onSelect = onSelect,
    )
}

@Composable
internal fun ChoiceMenuRow(
    label: String,
    options: List<ChoiceMenuOption>,
    selectedLabel: String,
    description: String? = null,
    activeOutlineColor: Color? = null,
    activeOutlineSecondaryColor: Color? = null,
    selectedValue: String? = null,
    enabled: Boolean = true,
    onSelect: (String) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }
    val showDescription = rememberShowControlDescription(label, description)
    BackHandler(enabled = enabled && expanded) { expanded = false }
    val autoLabel = stringResource(R.string.option_auto)
    val style = controlRowStyle()
    val textMeasurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val displayLabel = selectedLabel.ifBlank { autoLabel }
    val inlineValue = style.grouped && activeOutlineColor == null
    val inputMode = LocalInputModeManager.current
    val valueStyle = if (inlineValue) MaterialTheme.typography.bodyMedium else MaterialTheme.typography.labelLarge
    val labels: @Composable RowScope.() -> Unit = {
        ControlRowLabels(
            label = label,
            value = null,
            expandedDescription = null,
            enabled = enabled,
            style = style,
        )
        if (showDescription != null) {
            ControlDescriptionButton(
                onClick = showDescription,
                modifier = Modifier.padding(horizontal = 2.dp),
                enabled = enabled,
            )
        }
    }
    val selector: @Composable () -> Unit = {
        Box {
            if (inlineValue) {
                val tint = if (enabled) MaterialTheme.colorScheme.primary else style.supportingColor.copy(alpha = 0.45f)
                Row(
                    modifier = Modifier.padding(start = 8.dp)
                        .background(accentSurface(), RoundedCornerShape(18.dp))
                        .padding(horizontal = 10.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        displayLabel, modifier = Modifier.weight(1f, fill = false),
                        style = valueStyle, color = tint, maxLines = 2, overflow = TextOverflow.Ellipsis,
                    )
                    Icon(Icons.Outlined.ExpandMore, null, modifier = Modifier.size(20.dp), tint = tint)
                }
            } else {
                OutlinedButton(onClick = { expanded = true }, enabled = enabled) {
                    Text(displayLabel, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                ControllerFocusFrame(
                    visible = enabled && activeOutlineColor != null,
                    cornerRadius = 20.dp,
                    tint = activeOutlineColor,
                    secondaryTint = activeOutlineSecondaryColor,
                    // Material's button keeps a 48 dp touch target around its visible 40 dp pill.
                    // Follow the pill so the Cinema orbit is vertically centered on the border.
                    verticalInset = 4.dp,
                )
            }
            OpenNowDropdownMenu(expanded = enabled && expanded, onDismissRequest = { expanded = false }) {
                val initialFocus = remember { FocusRequester() }
                val selected = options.firstOrNull {
                    it.enabled && (if (selectedValue == null) it.label == selectedLabel else it.value == selectedValue)
                } ?: options.firstOrNull { it.enabled }
                LaunchedEffect(selected, expanded) {
                    if (expanded && selected != null && inputMode.inputMode == InputMode.Keyboard) {
                        initialFocus.requestFocus()
                    }
                }
                options.forEach { option ->
                    var optionFocused by remember(option.value) { mutableStateOf(false) }
                    val choose = {
                        expanded = false
                        onSelect(option.value)
                    }
                    Box(Modifier.fillMaxWidth()) {
                        DropdownMenuItem(
                            text = {
                                val disabledAlpha = if (option.enabled) 1f else 0.48f
                                val badgeAlpha = if (option.enabled) 0.7f else 0.48f
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Text(
                                        option.label,
                                        color = if (option.enabled) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = disabledAlpha),
                                    )
                                    option.badge?.let { badge ->
                                        Text(
                                            badge,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = badgeAlpha),
                                            style = MaterialTheme.typography.labelSmall,
                                            fontWeight = FontWeight.Bold,
                                            modifier = Modifier
                                                .border(1.dp, MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = if (option.enabled) 0.3f else 0.2f), RoundedCornerShape(3.dp))
                                                .padding(horizontal = 4.dp, vertical = 1.dp),
                                        )
                                    }
                                }
                            },
                            enabled = option.enabled,
                            modifier = Modifier.fillMaxWidth()
                                .then(if (option === selected) Modifier.focusRequester(initialFocus) else Modifier)
                                .onFocusChanged { optionFocused = option.enabled && it.hasFocus }
                                .onPreviewKeyEvent { event ->
                                    // A popup has its own window, outside MainActivity's gamepad mapping.
                                    when (event.key) {
                                        Key.ButtonA, Key.ButtonB -> {
                                            if (event.type == KeyEventType.KeyUp && expanded) {
                                                if (event.key == Key.ButtonB) expanded = false
                                                else if (option.enabled) choose()
                                            }
                                            true
                                        }
                                        else -> false
                                    }
                                },
                            onClick = choose,
                        )
                        InteractionFocusFrame(
                            visible = optionFocused,
                            cornerRadius = 4.dp,
                            cinemaEffectEnabled = LocalAbsoluteCinemaEverywhere.current,
                        )
                        ControllerFocusFrame(
                            visible = !optionFocused && activeOutlineColor != null &&
                                (if (selectedValue == null) option.label == selectedLabel else option.value == selectedValue),
                            cornerRadius = 4.dp,
                            tint = activeOutlineColor,
                            secondaryTint = activeOutlineSecondaryColor,
                        )
                    }
                }
            }
        }
    }
    ControlRow(
        onClick = { expanded = true },
        onLongClick = showDescription,
        enabled = enabled,
    ) {
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            // Compare natural text widths before the button can squeeze the weighted label.
            // Include the button's horizontal padding and the optional help touch target.
            val labelWidth = textMeasurer.measure(
                label, style.labelStyle.copy(fontWeight = style.labelWeight), softWrap = false,
            ).size.width
            val valueWidth = textMeasurer.measure(
                displayLabel, valueStyle, softWrap = false,
            ).size.width
            val chromeWidth = with(density) {
                val selectorWidth = if (inlineValue) 54.dp else 48.dp
                (selectorWidth + if (showDescription == null) 0.dp else 52.dp).roundToPx()
            }
            val stacked = labelWidth + valueWidth + chromeWidth > constraints.maxWidth
            Column(verticalArrangement = Arrangement.spacedBy(style.contentGap)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    labels()
                    if (!stacked) selector()
                }
                if (stacked) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                        selector()
                    }
                }
            }
        }
    }

}

@Composable
internal fun ChoiceOptionRow(
    label: String,
    options: List<SettingsChoiceOption>,
    selectedValue: String,
    description: String? = null,
    selectedDisplayLabel: String? = null,
    onSelect: (String) -> Unit,
) {
    val selectedLabel = selectedDisplayLabel ?: options.firstOrNull { it.value == selectedValue }?.label ?: selectedValue
    ChoiceMenuRow(label, options.map { ChoiceMenuOption(value = it.value, label = it.label) },
        selectedLabel, description = description, selectedValue = selectedValue, onSelect = onSelect)
}
