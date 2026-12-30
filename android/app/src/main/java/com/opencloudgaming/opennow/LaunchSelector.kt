@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.opencloudgaming.opennow

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** Both launch steps keep their own state, focus requesters and modal scrim. */
@Composable
internal fun LaunchSelectorCard(
    game: GameInfo,
    subtitle: String,
    modifier: Modifier,
    widthFraction: Float,
    heightFraction: Float,
    opaqueBackground: Boolean = false,
    options: @Composable (Modifier) -> Unit,
) {
    val space = LocalSpaceUiPresentation.current
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val horizontal = isPhoneLandscape(maxWidth, maxHeight)
        val size = if (horizontal) Modifier.padding(end = 12.dp).fillMaxSize(.9f)
            else Modifier.fillMaxWidth(widthFraction).fillMaxHeight(heightFraction)
        val shape = if (space) RoundedCornerShape(8.dp) else panelShape(32)
        val background = when {
            space -> SpaceInk
            opaqueBackground && glassEnabled -> MaterialTheme.colorScheme.surface.copy(alpha = 1f)
            else -> MaterialTheme.colorScheme.surface
        }
        Card(
            modifier = modifier.align(if (horizontal) Alignment.CenterEnd else Alignment.Center).then(size).glassEdge(shape),
            colors = CardDefaults.cardColors(containerColor = background, contentColor = TextPrimary),
            shape = shape,
        ) {
            if (horizontal) {
                Row(Modifier.fillMaxSize().padding(14.dp), horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                    LaunchSelectorSummary(game, subtitle, true, Modifier.width(190.dp).fillMaxHeight())
                    options(Modifier.weight(1f).fillMaxHeight())
                }
            } else {
                Column(Modifier.fillMaxSize().padding(18.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    LaunchSelectorSummary(game, subtitle, false, Modifier.fillMaxWidth())
                    options(Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun LaunchSelectorSummary(game: GameInfo, subtitle: String, horizontal: Boolean, modifier: Modifier) {
    val banner = gameTvBannerImageUrl(LocalContext.current, game)
    val labels: @Composable (Modifier) -> Unit = { layout ->
        Column(layout, verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(game.title, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold,
                maxLines = if (horizontal) 2 else 1, overflow = TextOverflow.Ellipsis)
            Text(subtitle, color = if (LocalSpaceUiPresentation.current) SpaceMuted else MaterialTheme.colorScheme.primary,
                style = MaterialTheme.typography.labelLarge, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
    }
    if (horizontal) {
        Column(modifier, verticalArrangement = Arrangement.spacedBy(10.dp)) {
            UrlImage(banner, Modifier.fillMaxWidth().weight(1f, fill = false).aspectRatio(16f / 9f)
                .clip(RoundedCornerShape(20.dp)), fallbackUrl = game.imageUrl)
            labels(Modifier)
        }
    } else {
        Row(modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            UrlImage(banner, Modifier.width(94.dp).aspectRatio(16f / 9f).clip(RoundedCornerShape(16.dp)),
                fallbackUrl = game.imageUrl)
            labels(Modifier.weight(1f))
        }
    }
}

@Composable
internal fun LaunchSelectorAction(
    label: String,
    modifier: Modifier,
    enabled: Boolean = true,
    tonal: Boolean = false,
    onClick: () -> Unit,
) {
    var focused by remember { mutableStateOf(false) }
    androidx.compose.material3.Button(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.heightIn(min = 52.dp).onFocusChanged { focused = it.isFocused },
        shapes = ButtonDefaults.shapesFor(ButtonDefaults.MediumContainerHeight),
        colors = if (tonal) ButtonDefaults.buttonColors(
            containerColor = accentSurface(),
            contentColor = MaterialTheme.colorScheme.primary,
        ) else ButtonDefaults.buttonColors(),
        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 8.dp),
        border = if (focused && LocalControllerFocusEnabled.current) BorderStroke(3.dp, LocalActiveSelectionColor.current) else null,
    ) {
        Text(label, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleMedium)
    }
}
