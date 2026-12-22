package com.opencloudgaming.opennow

import com.opencloudgaming.opennow.ui.theme.LocalReduceMotion
import androidx.compose.animation.core.*
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

internal enum class CloudBrand(val title: String, val color: Color) {
    GeForce("GeForce NOW", Color(0xFF8DE43C)),
    Boosteroid(boosteroidLoginProvider.displayName, Color(0xFF459EFF)),
    Xbox(xboxLoginProvider.displayName, Color(0xFF62DC73)),
    Luna("Amazon Luna", Color(0xFFAA72FF)),
}

internal val SavedAccount.brand: CloudBrand
    get() = when (providerCode) {
        BOOSTEROID_PROVIDER_CODE -> CloudBrand.Boosteroid
        XBOX_PROVIDER_CODE -> CloudBrand.Xbox
        "LUNA" -> CloudBrand.Luna
        else -> CloudBrand.GeForce
    }

internal fun partnerFlipDegrees(phase: Float): Float =
    180f * (((phase - .16f) / .14f).coerceIn(0f, 1f) + ((phase - .79f) / .14f).coerceIn(0f, 1f))

@Composable
internal fun CloudAccountIcon(account: SavedAccount?, size: Dp, animate: Boolean) {
    if (account == null) {
        OpenNowAppIcon(size, animate)
        return
    }
    val brand = account.brand
    if (!animate || LocalReduceMotion.current || LocalLightweightUi.current) {
        if (brand == CloudBrand.Luna) CloudIconFace(account, size) else AccountProfileBadge(account, size)
        return
    }
    if (brand == CloudBrand.GeForce) {
        OpenNowAppIcon(size, animate = true)
        return
    }
    key(account.providerCode, account.userId) {
        val phase = rememberInfiniteTransition(label = "cloud-account").animateFloat(
            0f, 1f, infiniteRepeatable(tween(4200, easing = LinearEasing)), label = "flip",
        )
        // Keep both faces mounted so the gamerpic stays loaded between turns.
        fun Modifier.face(back: Boolean) = graphicsLayer {
            val degrees = partnerFlipDegrees(phase.value)
            val showBack = degrees >= 90f && degrees < 270f
            alpha = if (showBack == back) 1f else 0f
            rotationY = degrees - if (back) 180f else 0f
            cameraDistance = 12f * density
            translationY = activeLogoFloatOffsetDp(phase.value).dp.toPx()
            compositingStrategy = CompositingStrategy.Offscreen
        }
        Box(Modifier.size(size), contentAlignment = Alignment.Center) {
            Image(
                painterResource(R.drawable.opennow_icon), null,
                Modifier.size(size).face(false).drawWithCache {
                    val tint = Brush.linearGradient(listOf(lerp(brand.color, Color.White, .35f), brand.color))
                    onDrawWithContent {
                        drawContent()
                        if (brand != CloudBrand.Xbox) drawRect(tint, blendMode = BlendMode.SrcIn)
                    }
                }, contentScale = ContentScale.Fit,
            )
            Box(Modifier.size(size).face(true).drawWithContent {
                drawContent()
                val progress = (phase.value - .31f) / .24f
                if (progress in 0f..1f) {
                    val x = (progress * 1.5f - .25f) * this.size.width
                    val center = Offset(x, this.size.height - x)
                    val radius = Offset(this.size.width * .22f, -this.size.height * .22f)
                    drawRect(Brush.linearGradient(
                        listOf(Color.Transparent, Color.White.copy(alpha = .66f), Color.Transparent),
                        center - radius, center + radius,
                    ), blendMode = BlendMode.SrcAtop)
                }
            }) { CloudIconFace(account, size) }
        }
    }
}

@Composable
private fun CloudIconFace(account: SavedAccount, size: Dp) {
    when (account.brand) {
        CloudBrand.GeForce -> OpenNowAppIcon(size)
        CloudBrand.Xbox -> AccountProfileBadge(account, size)
        // App icons from cloud.boosteroid.com/favicon.ico and luna.amazon.com.
        CloudBrand.Boosteroid -> Image(painterResource(R.drawable.ic_cloud_boosteroid), null, Modifier.size(size))
        CloudBrand.Luna -> Image(painterResource(R.drawable.ic_cloud_luna), null, Modifier.size(size))
    }
}

@Composable
internal fun AccountProfileBadge(account: SavedAccount, size: Dp) {
    val name = account.displayName.ifBlank { account.email.orEmpty() }.ifBlank { account.brand.title }
    ExpressiveBadge(size, profile = true) {
        Text(
            name.substring(0, name.offsetByCodePoints(0, 1)).uppercase(),
            style = if (size >= 56.dp) MaterialTheme.typography.titleLarge else MaterialTheme.typography.titleMedium,
        )
        account.avatarUrl?.takeIf { it.isNotBlank() }?.let { url ->
            coil3.compose.AsyncImage(
                model = url,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
            )
        }
    }
}
