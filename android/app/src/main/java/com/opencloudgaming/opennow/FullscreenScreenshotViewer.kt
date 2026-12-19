package com.opencloudgaming.opennow

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ChevronLeft
import androidx.compose.material.icons.outlined.ChevronRight
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.*
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.opencloudgaming.opennow.ui.theme.LocalReduceMotion
import kotlinx.coroutines.launch

@Composable
internal fun FullscreenScreenshotViewer(
    screenshots: List<String>,
    initialIndex: Int,
    requestWidth: Int,
    onDismiss: () -> Unit,
) {
    val pager = rememberPagerState(initialPage = initialIndex.coerceIn(screenshots.indices)) { screenshots.size }
    val scope = rememberCoroutineScope()
    val reduced = LocalReduceMotion.current
    var showControls by remember { mutableStateOf(true) }
    fun moveBy(delta: Int) {
        val target = (pager.currentPage + delta).coerceIn(screenshots.indices)
        scope.launch {
            if (reduced) pager.scrollToPage(target) else pager.animateScrollToPage(target)
        }
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(
            Modifier.fillMaxSize().background(Color.Black)
                .onPreviewKeyEvent { event ->
                    val delta = when (event.key) {
                        Key.DirectionLeft -> -1
                        Key.DirectionRight -> 1
                        else -> return@onPreviewKeyEvent false
                    }
                    if (event.type == KeyEventType.KeyDown) moveBy(delta)
                    true
                },
        ) {
            HorizontalPager(
                state = pager,
                modifier = Modifier.fillMaxSize().pointerInput(Unit) {
                    detectTapGestures { showControls = !showControls }
                },
                pageSpacing = 12.dp,
                beyondViewportPageCount = 1,
                key = { screenshots[it] },
            ) { page ->
                UrlImage(
                    url = optimizedNvidiaImageUrl(screenshots[page], requestWidth),
                    modifier = Modifier.fillMaxSize(),
                    contentScale = ContentScale.Fit,
                    fullscreen = true,
                )
            }
            if (showControls) {
                val scrim = Color.Black.copy(alpha = .76f)
                FilledIconButton(
                    onClick = onDismiss,
                    modifier = Modifier.align(Alignment.TopEnd).safeDrawingPadding().padding(12.dp).size(48.dp),
                    colors = IconButtonDefaults.filledIconButtonColors(containerColor = scrim, contentColor = Color.White),
                ) {
                    Icon(Icons.Outlined.Close, stringResource(R.string.action_dismiss))
                }
                if (screenshots.size > 1) {
                    Surface(
                        modifier = Modifier.align(Alignment.BottomCenter).safeDrawingPadding().padding(16.dp),
                        shape = CircleShape,
                        color = scrim,
                        contentColor = Color.White,
                    ) {
                        Row(Modifier.padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
                            IconButton(onClick = { moveBy(-1) }, enabled = pager.currentPage > 0) {
                                Icon(Icons.Outlined.ChevronLeft, "Previous screenshot")
                            }
                            Text("${pager.currentPage + 1} / ${screenshots.size}",
                                Modifier.padding(horizontal = 12.dp), style = MaterialTheme.typography.titleMedium)
                            IconButton(onClick = { moveBy(1) }, enabled = pager.currentPage < screenshots.lastIndex) {
                                Icon(Icons.Outlined.ChevronRight, "Next screenshot")
                            }
                        }
                    }
                }
            }
        }
    }
}
