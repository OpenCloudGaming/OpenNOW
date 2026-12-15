package com.opencloudgaming.opennow

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.SportsEsports
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.opencloudgaming.opennow.ui.theme.OpenNowSpacing

@Composable
internal fun SetupWelcomeStep(compact: Boolean, tvProfile: Boolean) {
    if (LocalSpaceUiPresentation.current) {
        SpaceWelcomeStep(tvProfile)
        return
    }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val sideBySide = compact && maxWidth >= 480.dp
        val content = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).heightIn(min = maxHeight)
        if (sideBySide) {
            Row(content, verticalAlignment = Alignment.CenterVertically) {
                SetupCloudArt(Modifier.weight(1f))
                SetupWelcomeTitle(Modifier.weight(1f), TextAlign.Start)
            }
        } else {
            Column(
                content.padding(vertical = OpenNowSpacing.lg),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(OpenNowSpacing.lg, Alignment.CenterVertically),
            ) {
                SetupCloudArt(Modifier.widthIn(max = if (compact) 180.dp else 380.dp).fillMaxWidth())
                SetupWelcomeTitle(Modifier.widthIn(max = 300.dp), TextAlign.Center)
            }
        }
    }
}

@Composable
private fun SpaceWelcomeStep(tvProfile: Boolean) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val wide = maxWidth >= 560.dp
        Row(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).heightIn(min = maxHeight),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                Modifier.weight(1.2f).padding(vertical = OpenNowSpacing.lg),
                verticalArrangement = Arrangement.spacedBy(OpenNowSpacing.md),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(OpenNowSpacing.sm),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Outlined.SportsEsports, null, tint = SpaceIce)
                    Text(
                        stringResource(R.string.space_ui_name),
                        color = SpaceIce,
                        style = MaterialTheme.typography.titleSmall,
                        letterSpacing = 2.sp,
                    )
                }
                SetupWelcomeTitle(Modifier, TextAlign.Start)
                Text(
                    stringResource(if (tvProfile) R.string.setup_space_tv_hint else R.string.setup_space_handheld_hint),
                    color = SpaceMuted,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
            if (wide) SetupCloudArt(Modifier.weight(1f))
        }
    }
}

@Composable
private fun SetupWelcomeTitle(modifier: Modifier, alignment: TextAlign) {
    Column(
        modifier,
        verticalArrangement = Arrangement.spacedBy(OpenNowSpacing.sm),
        horizontalAlignment = if (alignment == TextAlign.Center) Alignment.CenterHorizontally else Alignment.Start,
    ) {
        Text(
            stringResource(R.string.app_name),
            modifier = Modifier.semantics { heading() },
            color = MaterialTheme.colorScheme.onBackground,
            style = MaterialTheme.typography.displayLarge,
            textAlign = alignment,
        )
        Text(
            stringResource(R.string.setup_intro_tagline),
            color = MaterialTheme.colorScheme.onBackground.copy(alpha = 0.76f),
            style = MaterialTheme.typography.bodyLarge.copy(lineBreak = LineBreak.Heading),
            textAlign = alignment,
        )
    }
}

/** Static controller shapes and signal trails around the app mark. No animation loop. */
@Composable
private fun SetupCloudArt(modifier: Modifier) {
    val accent = MaterialTheme.colorScheme.primary
    Box(
        modifier.aspectRatio(1.6f).drawWithCache {
            val w = size.width
            val glow = Brush.radialGradient(
                listOf(accent.copy(alpha = 0.18f), Color.Transparent),
                radius = size.height / 2,
            )
            val thin = Stroke(1.dp.toPx())
            val line = 2.dp.toPx()
            val symbol = w * 0.019f
            onDrawBehind {
                drawCircle(glow, radius = size.height / 2)
                rotate(-18f) {
                    repeat(3) { index ->
                        val radius = Offset(w * (0.31f + index * 0.07f), w * (0.15f + index * 0.04f))
                        drawOval(
                            accent.copy(alpha = 0.21f - index * 0.06f),
                            topLeft = center - radius,
                            size = Size(radius.x * 2, radius.y * 2),
                            style = thin,
                        )
                    }
                }
                val plus = Offset(w * 0.23f, w * 0.12f)
                val x = Offset(symbol, 0f)
                val y = Offset(0f, symbol)
                drawLine(accent, plus - x, plus + x, line)
                drawLine(accent, plus - y, plus + y, line)
                drawCircle(accent, symbol, Offset(w * 0.81f, w * 0.47f), style = Stroke(line))
                drawCircle(accent, w * 0.008f, Offset(w * 0.7f, w * 0.09f))
                drawCircle(accent, w * 0.006f, Offset(w * 0.15f, w * 0.48f))
            }
        },
        contentAlignment = Alignment.Center,
    ) {
        Image(painterResource(R.drawable.opennow_logo_mark), null, Modifier.fillMaxWidth(0.43f))
    }
}
