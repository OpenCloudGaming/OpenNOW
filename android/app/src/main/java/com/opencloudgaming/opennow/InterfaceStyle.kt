package com.opencloudgaming.opennow

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp

internal enum class InterfaceStyle(val label: Int) {
    Default(R.string.setup_background_default),
    Material3(R.string.interface_material_3),
    LiquidGlass(R.string.interface_liquid_glass),
}

// Keep the existing rounded-card setting readable by older clients and backups.
internal val AppSettings.interfaceStyle: InterfaceStyle
    get() = when {
        liquidGlass -> InterfaceStyle.LiquidGlass
        expressiveUi -> InterfaceStyle.Material3
        else -> InterfaceStyle.Default
    }

internal fun AppSettings.withInterfaceStyle(style: InterfaceStyle) = copy(
    expressiveUi = style != InterfaceStyle.Default,
    liquidGlass = style == InterfaceStyle.LiquidGlass,
)

internal val LocalLightweightUi = compositionLocalOf { false }
internal val LocalInterfaceStyle = compositionLocalOf { InterfaceStyle.Material3 }
internal val glassEnabled: Boolean
    @Composable get() = LocalInterfaceStyle.current == InterfaceStyle.LiquidGlass && !LocalSpaceUiPresentation.current

@Composable
internal fun panelShape(material: Int = 24) = RoundedCornerShape(when (LocalInterfaceStyle.current) {
    InterfaceStyle.Default -> 14.dp
    InterfaceStyle.Material3 -> material.dp
    InterfaceStyle.LiquidGlass -> 30.dp
})

/** A single cached stroke for surfaces that already supply their own clipping and fill. */
@Composable
internal fun glassRim(prominent: Boolean = false, opacity: Float = 1f): BorderStroke {
    val simple = LocalLightweightUi.current && !prominent
    return remember(simple, prominent, opacity) {
        if (simple) return@remember BorderStroke(1.dp, Color.White.copy(alpha = .11f * opacity))
        fun white(alpha: Int) = Color.White.copy(alpha = alpha / 255f * opacity)
        val bright = white(if (prominent) 0x48 else 0x30)
        BorderStroke(1.dp, Brush.linearGradient(
            0f to bright, .24f to white(0x16), .52f to white(0x09),
            .83f to white(0x18), 1f to bright,
        ))
    }
}

/** Draw the edge and reflection separately from the translucent fill, keeping text fully opaque. */
@Composable
internal fun Modifier.glassEdge(
    shape: Shape,
    enabled: Boolean = glassEnabled,
    prominent: Boolean = false,
): Modifier {
    if (!enabled) return this
    val edge = border(glassRim(prominent), shape).clip(shape)
    if (LocalLightweightUi.current) return edge
    return edge.drawWithCache {
        val sheen = Brush.verticalGradient(
            0f to Color(0x10ffffff), .08f to Color(0x06ffffff), .5f to Color.Transparent,
            .91f to Color(0x03ffffff), 1f to Color(0x0cffffff),
        )
        val lip = Brush.verticalGradient(
            0f to Color(0x20ffffff), .12f to Color.Transparent,
            .84f to Color.Transparent, 1f to Color(0x16ffffff),
        )
        val outline = shape.createOutline(size, layoutDirection, this)
        val stroke = androidx.compose.ui.graphics.drawscope.Stroke(3.dp.toPx())
        onDrawWithContent {
            drawContent()
            drawRect(sheen)
            drawOutline(outline, lip, style = stroke)
        }
    }
}

/** Match the grouped settings cards on scrollable panes without tinting individual rows. */
@Composable
internal fun Modifier.glassSectionPanel(): Modifier {
    if (!glassEnabled) return this
    return glassEdge(panelShape()).background(MaterialTheme.colorScheme.surfaceVariant)
}

@Composable
internal fun Modifier.glassBackdrop(): Modifier {
    if (!glassEnabled || LocalLightweightUi.current) return this
    val tint = MaterialTheme.colorScheme.primary
    return drawWithCache {
        val radius = size.maxDimension * .68f
        val top = Brush.radialGradient(listOf(tint.copy(alpha = .36f), Color.Transparent),
            Offset(size.width * .9f, 0f), radius)
        val lower = Brush.radialGradient(listOf(Color(0x66477CD7), Color.Transparent),
            Offset(0f, size.height * .82f), radius)
        onDrawBehind { drawRect(top); drawRect(lower) }
    }
}

@Composable
internal fun InterfaceStylePicker(settings: AppSettings, unlocked: Boolean, onSettingsChange: (AppSettings) -> Unit) {
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(stringResource(R.string.interface_style), style = MaterialTheme.typography.titleMedium,
            color = colors.onSurface, fontWeight = FontWeight.SemiBold)
        Row(Modifier.fillMaxWidth().selectableGroup().height(IntrinsicSize.Min),
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            InterfaceStyle.entries.forEach { style ->
                val enabled = unlocked || style == InterfaceStyle.Default
                val selected = if (unlocked) settings.interfaceStyle == style else style == InterfaceStyle.Default
                var focused by remember { mutableStateOf(false) }
                val glass = style == InterfaceStyle.LiquidGlass
                val shape = RoundedCornerShape(when (style) {
                    InterfaceStyle.Default -> 10.dp
                    InterfaceStyle.Material3 -> 20.dp
                    InterfaceStyle.LiquidGlass -> 26.dp
                })
                val fill = if (glass) remember {
                    Brush.linearGradient(listOf(Color(0xff43616c), Color(0xff192737), Color(0xff394561)))
                } else SolidColor(if (selected) colors.primary else Panel)
                val ink = when {
                    !enabled -> Color.White.copy(alpha = .72f)
                    selected && !glass -> colors.onPrimary
                    else -> Color.White
                }
                Column(
                    Modifier.weight(1f).fillMaxHeight().clip(shape).background(fill)
                        .glassEdge(shape, glass)
                        .border(if (focused) 3.dp else 2.dp, when {
                            focused -> Color.White
                            selected -> colors.primary
                            else -> Color.Transparent
                        }, shape)
                        .onFocusChanged { focused = it.isFocused }
                        .selectable(selected, enabled = enabled, role = Role.RadioButton) {
                            if (enabled && !selected) onSettingsChange(settings.withInterfaceStyle(style))
                        }
                        .padding(horizontal = 4.dp, vertical = 12.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(7.dp, Alignment.CenterVertically),
                ) {
                    if (!enabled) {
                        Icon(Icons.Rounded.Lock, null, Modifier.size(22.dp), tint = ink)
                    } else {
                        Box(Modifier.size(22.dp).border(1.dp, ink.copy(alpha = .65f), CircleShape), Alignment.Center) {
                            if (selected) Icon(Icons.Rounded.Check, null, Modifier.size(16.dp), tint = ink)
                        }
                    }
                    Text(stringResource(style.label), color = ink, textAlign = TextAlign.Center,
                        style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.Bold)
                }
            }
        }
    }
}
