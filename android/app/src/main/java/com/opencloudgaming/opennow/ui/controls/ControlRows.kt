package com.opencloudgaming.opennow.ui.controls

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.SliderState
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.clearAndSetSemantics
import com.opencloudgaming.opennow.ui.theme.LocalReduceForegroundMotion
import com.opencloudgaming.opennow.ui.theme.OpenNowMotion
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.LocalSpaceUiPresentation
import com.opencloudgaming.opennow.rememberSpaceInteraction
import com.opencloudgaming.opennow.R
import com.opencloudgaming.opennow.InteractionFocusFrame
import com.opencloudgaming.opennow.LocalAbsoluteCinemaEverywhere
import com.opencloudgaming.opennow.formatSliderValue
import com.opencloudgaming.opennow.handleSliderDpadInput
import com.opencloudgaming.opennow.ui.theme.numeric
import kotlin.math.roundToInt

/**
 * A labelled toggle.
 *
 * [value] is an always-visible subtitle reflecting the current state ("Muted", "Fixed") — the
 * stream panel uses it. [description] is long-form help hidden behind an info button — settings
 * uses that. They are independent; a row may have both.
 */
@Composable
internal fun ControlSwitchRow(
    label: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    value: String? = null,
    description: String? = null,
    enabled: Boolean = true,
    indentLevel: Int = 0,
    style: ControlRowStyle = controlRowStyle(),
) {
    val showDescription = rememberShowControlDescription(label, description)
    val toggle = { if (enabled) onCheckedChange(!checked) }
    ControlRow(
        modifier = modifier,
        onClick = toggle,
        onLongClick = showDescription,
        enabled = enabled,
        indentLevel = indentLevel,
        style = style,
    ) {
        ControlRowLabels(
            label = label,
            value = value,
            expandedDescription = null,
            enabled = enabled,
            style = style,
        )
        if (showDescription != null) {
            ControlDescriptionButton(onClick = showDescription, modifier = Modifier.width(40.dp))
        }
        Switch(checked = checked, enabled = enabled, onCheckedChange = onCheckedChange)
    }
}

/** A row that opens a sub-page, showing the current selection and a chevron. */
@Composable
internal fun ControlNavigationRow(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    value: String? = null,
    enabled: Boolean = true,
    indentLevel: Int = 0,
    style: ControlRowStyle = controlRowStyle(),
    leadingIcon: ImageVector? = null,
) {
    ControlRow(
        modifier = modifier,
        onClick = onClick,
        enabled = enabled,
        indentLevel = indentLevel,
        style = style,
    ) {
        if (leadingIcon != null) {
            Icon(leadingIcon, contentDescription = null,
                tint = style.labelColor.copy(alpha = if (enabled) 1f else DISABLED_ALPHA),
                modifier = Modifier.size(24.dp))
            Spacer(Modifier.width(12.dp))
        }
        ControlRowLabels(label, value, expandedDescription = null, enabled = enabled, style = style)
        Icon(
            painter = painterResource(R.drawable.ic_chevron_right),
            contentDescription = null,
            tint = style.supportingColor,
            modifier = Modifier.width(22.dp),
        )
    }
}

/** A row whose trailing slot is a verb — "Open", "Reset" — rather than a control. */
@Composable
internal fun ControlActionRow(
    label: String,
    actionLabel: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    value: String? = null,
    enabled: Boolean = true,
    indentLevel: Int = 0,
    style: ControlRowStyle = controlRowStyle(),
) {
    ControlRow(
        modifier = modifier,
        onClick = onClick,
        enabled = enabled,
        indentLevel = indentLevel,
        style = style,
    ) {
        ControlRowLabels(label, value, expandedDescription = null, enabled = enabled, style = style)
        Text(
            actionLabel,
            color = MaterialTheme.colorScheme.primary,
            style = MaterialTheme.typography.labelMedium,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/**
 * A labelled slider with a formatted readout.
 *
 * [onChange] commits — it fires on release, and on each D-pad step. [onChangePreview] fires on
 * every drag frame and exists for the touch-layout sliders, where watching the overlay move while
 * dragging *is* the feature. Leave it null and the value is only written once, on release.
 */
@Composable
internal fun ControlSliderRow(
    label: String,
    value: Float,
    min: Float,
    max: Float,
    step: Float,
    onChange: (Float) -> Unit,
    modifier: Modifier = Modifier,
    unit: String? = null,
    valueFormatter: ((Float) -> String)? = null,
    description: String? = null,
    descriptionProvider: ((Float) -> String?)? = null,
    onChangePreview: ((Float) -> Unit)? = null,
    style: ControlRowStyle = controlRowStyle(),
    enabled: Boolean = true,
    sliderLayoutDirection: LayoutDirection = LocalLayoutDirection.current,
) {
    var local by remember(value) { mutableFloatStateOf(value) }
    val showDescription = rememberShowControlDescription(label, description)
    val focusManager = LocalFocusManager.current
    var focused by remember { mutableStateOf(false) }
    val space = LocalSpaceUiPresentation.current
    val motion = if (space) rememberSpaceInteraction(focused) else null
    val hoverInteraction = motion?.source ?: remember { MutableInteractionSource() }
    val hovered by hoverInteraction.collectIsHoveredAsState()
    val showFocus = style.showFocusRing && focused
    val bonanzaActive = LocalAbsoluteCinemaEverywhere.current
    val quantize = { raw: Float -> ((raw / step).roundToInt() * step).coerceIn(min, max) }
    Box(modifier.fillMaxWidth().groupedRow(style)) {
        Column(
            Modifier
                .fillMaxWidth()
                .then(motion?.modifier ?: Modifier)
                .hoverable(hoverInteraction, enabled = enabled)
                .controlRowContainer(style = style, showFocus = showFocus, emphasis = motion?.emphasis),
        ) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    label,
                    Modifier.weight(1f),
                    color = MaterialTheme.colorScheme.onSurface.copy(alpha = if (enabled) 1f else DISABLED_ALPHA),
                    style = style.labelStyle,
                    fontWeight = style.labelWeight,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                SliderReadout(
                    local, formatSliderValue(local, min, max, step, unit, valueFormatter),
                    color = if (enabled) style.supportingColor else style.supportingColor.copy(alpha = DISABLED_ALPHA),
                )
                if (showDescription != null) {
                    ControlDescriptionButton(
                        onClick = showDescription,
                        modifier = Modifier.width(40.dp),
                        enabled = enabled,
                    )
                }
            }
            CompositionLocalProvider(LocalLayoutDirection provides sliderLayoutDirection) {
                val slider = remember(min, max) { SliderState(local, trackRange = min..max) }
                slider.value = local
                val colors = if (style.grouped) SliderDefaults.colors(
                    inactiveTrackColor = style.supportingColor.copy(alpha = 0.28f),
                ) else SliderDefaults.colors()
                Slider(
                    state = slider,
                    colors = colors,
                    enabled = enabled,
                    modifier = Modifier
                        .onFocusChanged { focused = style.focusable && it.isFocused }
                        .onPreviewKeyEvent {
                            enabled && handleSliderDpadInput(it, local, min, max, step, focusManager) { next ->
                                local = quantize(next)
                                onChange(local)
                            }
                        },
                    interactionSource = hoverInteraction,
                    thumb = {
                        if (style.grouped) {
                            SliderDefaults.Thumb(hoverInteraction, enabled = enabled, colors = colors, thumbSize = DpSize(18.dp, 18.dp))
                        } else {
                            SliderDefaults.Thumb(hoverInteraction, enabled = enabled, colors = colors)
                        }
                    },
                    track = { state ->
                        if (style.grouped) {
                            SliderDefaults.Track(
                                sliderState = state, enabled = enabled, colors = colors,
                                modifier = Modifier.height(6.dp), thumbTrackGapSize = 0.dp, drawStopIndicator = null,
                            )
                        } else {
                            SliderDefaults.Track(sliderState = state, enabled = enabled, colors = colors)
                        }
                    },
                    onValueChange = {
                        local = quantize(it)
                        onChangePreview?.invoke(local)
                    },
                    onValueChangeFinished = { onChange(local) },
                )
            }
            descriptionProvider?.invoke(local)?.let { description ->
                Spacer(Modifier.height(2.dp))
                Text(
                    description,
                    color = style.supportingColor.copy(alpha = 0.8f),
                    style = MaterialTheme.typography.labelSmall,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        InteractionFocusFrame(
            visible = !space && (focused || (hovered && bonanzaActive)),
            cornerRadius = 14.dp,
            cinemaEffectEnabled = bonanzaActive,
        )
    }
}

/** Keep only one outgoing number, even when a drag crosses dozens of steps in a second. */
@Composable
internal fun SliderReadout(
    value: Float,
    label: String,
    color: Color = MaterialTheme.colorScheme.onSurface,
    style: TextStyle = MaterialTheme.typography.labelLarge.numeric(),
) {
    if (LocalReduceForegroundMotion.current) {
        Text(label, style = style, color = color)
        return
    }
    val shift = remember { Animatable(0f) }
    var previous by remember { mutableFloatStateOf(value) }
    var previousLabel by remember { mutableStateOf(label) }
    var outgoing by remember { mutableStateOf<String?>(null) }
    var direction by remember { mutableFloatStateOf(1f) }
    LaunchedEffect(outgoing) {
        if (outgoing != null) {
            shift.animateTo(0f, tween(OpenNowMotion.DurationFast))
            outgoing = null
        }
    }
    LaunchedEffect(label) {
        if (previous != value && !shift.isRunning && outgoing == null) {
            direction = if (value > previous) 1f else -1f
            outgoing = previousLabel
            shift.snapTo(direction)
        }
        previous = value
        previousLabel = label
    }
    Box(Modifier.clipToBounds(), contentAlignment = Alignment.CenterEnd) {
        outgoing?.let {
            Text(it, style = style, color = color, maxLines = 1,
                modifier = Modifier.matchParentSize().clearAndSetSemantics {}.graphicsLayer {
                    translationY = (shift.value - direction) * size.height
                }, textAlign = TextAlign.End)
        }
        Text(label, style = style, color = color, modifier = Modifier.graphicsLayer {
            translationY = shift.value * size.height
        })
    }
}
