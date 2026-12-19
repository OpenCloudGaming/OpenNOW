package com.opencloudgaming.opennow.ui.controls

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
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
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderState
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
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
import androidx.compose.ui.text.style.TextOverflow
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
        Switch(
            checked = checked,
            enabled = enabled,
            onCheckedChange = onCheckedChange,
            thumbContent = if (style.grouped && checked) {
                { Icon(Icons.Rounded.Check, null, Modifier.size(16.dp)) }
            } else null,
        )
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
        Spacer(Modifier.width(12.dp))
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
                val readoutColor = when {
                    !enabled -> style.supportingColor.copy(alpha = DISABLED_ALPHA)
                    style.grouped -> MaterialTheme.colorScheme.primary
                    else -> style.supportingColor
                }
                // Only count through valid whole steps. FPS and other discrete choices jump by their own step.
                if (step == 1f && valueFormatter == null) {
                    AnimatedCount(local.roundToInt(), readoutColor) { count ->
                        if (unit == null) count.toString() else "$count $unit"
                    }
                } else {
                    SliderReadout(local, formatSliderValue(local, min, max, step, unit, valueFormatter), readoutColor)
                }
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
                Slider(
                    state = slider,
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

/** Animate only the readout. The thumb, preview callbacks and persisted value follow the finger. */
@Composable
internal fun AnimatedCount(
    target: Int,
    color: Color,
    style: TextStyle = MaterialTheme.typography.labelLarge.numeric(),
    format: @Composable (Int) -> String,
) {
    if (LocalReduceForegroundMotion.current) {
        Text(format(target), color = color, style = style)
        return
    }
    // Preserve velocity when another input arrives before the last frame has settled.
    val number by animateFloatAsState(
        targetValue = target.toFloat(),
        animationSpec = spring(dampingRatio = 1f, stiffness = 1800f, visibilityThreshold = 0.25f),
        label = "Count",
    )
    val count = number.roundToInt()
    SliderReadout(count.toFloat(), format(count), color, style)
}

/** Keys count from the units column so 99 → 100 does not shift the identity of every digit. */
@Composable
internal fun SliderReadout(
    value: Float,
    label: String,
    color: Color = MaterialTheme.colorScheme.onSurface,
    style: TextStyle = MaterialTheme.typography.labelLarge.numeric(),
) {
    val first = label.indexOfFirst(Char::isDigit)
    val last = label.indexOfLast(Char::isDigit)
    if (LocalReduceForegroundMotion.current || first < 0) {
        Text(label, style = style, color = color)
        return
    }
    val prefix = label.substring(0, first)
    val suffix = label.substring(last + 1)
    val digits = label.substring(first, last + 1)
    Row(Modifier.clearAndSetSemantics { text = AnnotatedString(label) }, verticalAlignment = Alignment.CenterVertically) {
        if (prefix.isNotEmpty()) Text(prefix, style = style, color = color)
        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
            Row {
                digits.forEachIndexed { index, char ->
                    key(digits.lastIndex - index) {
                        if (char.isDigit()) RollingDigit(char, value, color, style.numeric())
                        else Text(char.toString(), style = style, color = color)
                    }
                }
            }
        }
        if (suffix.isNotEmpty()) Text(suffix, style = style, color = color)
    }
}

@Composable
private fun RollingDigit(digit: Char, value: Float, color: Color, style: TextStyle) {
    val latest by rememberUpdatedState(digit)
    val number by rememberUpdatedState(value)
    val shift = remember { Animatable(0f) }
    var settled by remember { mutableStateOf(digit) }
    var turning by remember { mutableStateOf(false) }
    var direction by remember { mutableFloatStateOf(1f) }
    // Finish a single turn even if several new values arrive before the next frame.
    LaunchedEffect(Unit) {
        var previousValue = number
        snapshotFlow { latest to number }.collect { (current, target) ->
            if (current != settled) {
                direction = if (target > previousValue) 1f else -1f
                shift.snapTo(direction)
                turning = true
                shift.animateTo(0f, tween(OpenNowMotion.DurationFast))
                settled = latest
                turning = false
            }
            previousValue = number
        }
    }
    val moving = turning && settled != digit
    Box(Modifier.clipToBounds(), contentAlignment = Alignment.Center) {
        if (moving) Text(settled.toString(), style = style, color = color,
            modifier = Modifier.clearAndSetSemantics {}.graphicsLayer {
                translationY = (shift.value - direction) * size.height
            })
        Text((if (moving) digit else settled).toString(), style = style, color = color, modifier = Modifier.graphicsLayer {
            translationY = if (moving) shift.value * size.height else 0f
        })
    }
}
