@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.opencloudgaming.opennow

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.theme.LocalReduceMotion

@Composable
internal fun ExpressiveSection(enabled: Boolean = true, content: @Composable () -> Unit) {
    if (!enabled) {
        content()
        return
    }
    MaterialTheme(
        motionScheme = MaterialTheme.motionScheme,
        colorScheme = MaterialTheme.colorScheme,
        typography = MaterialTheme.typography,
        content = content,
    )
}

internal fun groupedRowShape(index: Int, lastIndex: Int): RoundedCornerShape {
    val top = if (index == 0) 24.dp else 6.dp
    val bottom = if (index == lastIndex) 24.dp else 6.dp
    return RoundedCornerShape(top, top, bottom, bottom)
}

@Composable
internal fun accentSurface() = lerp(MaterialTheme.colorScheme.surfaceVariant, MaterialTheme.colorScheme.primary, .11f)

@Composable
internal fun ExpressiveBadge(icon: ImageVector, size: Dp = 64.dp, profile: Boolean = false) {
    ExpressiveBadge(size, profile) {
        Icon(icon, null, modifier = Modifier.size(size / 2))
    }
}

@Composable
internal fun ExpressiveBadge(size: Dp, profile: Boolean = false, content: @Composable () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = Modifier.size(size),
        shape = when (LocalInterfaceStyle.current) {
            InterfaceStyle.Material3 -> MaterialShapes.Cookie9Sided.toShape()
            InterfaceStyle.Default -> if (profile) CircleShape else RoundedCornerShape(12.dp)
            InterfaceStyle.LiquidGlass -> CircleShape
        },
        color = colors.primary,
        contentColor = colors.onPrimary,
    ) {
        Box(contentAlignment = Alignment.Center) { content() }
    }
}

@Composable
internal fun ExpressiveLoading(size: Dp) {
    if (LocalReduceMotion.current || LocalInterfaceStyle.current != InterfaceStyle.Material3) CircularProgressIndicator(Modifier.size(size), strokeWidth = 2.dp)
    else LoadingIndicator(Modifier.size(size))
}

@Composable
internal fun ExpressiveProgress(progress: () -> Float, modifier: Modifier) {
    if (LocalReduceMotion.current || LocalInterfaceStyle.current != InterfaceStyle.Material3) LinearProgressIndicator(progress, modifier)
    else LinearWavyProgressIndicator(progress, modifier, trackColor = MaterialTheme.colorScheme.primary.copy(alpha = .2f))
}
