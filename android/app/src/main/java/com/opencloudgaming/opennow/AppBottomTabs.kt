package com.opencloudgaming.opennow

import android.os.Build
import android.view.WindowManager
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitLongPressOrCancellation
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.layer.GraphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.theme.LocalReduceMotion
import kotlin.math.roundToInt

private enum class MainTab(val page: AppPage, val icon: Int, val label: Int) {
    Store(AppPage.Home, R.drawable.ic_tab_store, R.string.nav_store),
    Library(AppPage.Library, R.drawable.ic_tab_library, R.string.nav_library),
    Settings(AppPage.Settings, R.drawable.ic_tab_settings, R.string.nav_settings),
}

@Composable
internal fun AppBottomTabs(
    page: AppPage,
    hasMessage: Boolean,
    onSearch: () -> Unit,
    onNavigate: (AppPage) -> Unit,
    backdrop: TabBackdrop? = null,
) {
    if (LocalInterfaceStyle.current != InterfaceStyle.Default) {
        FloatingBottomTabs(page, hasMessage, onSearch, onNavigate, backdrop)
        return
    }
    val colors = MaterialTheme.colorScheme
    NavigationBar(
        containerColor = colors.background,
        tonalElevation = 0.dp,
    ) {
        MainTab.entries.forEach { tab ->
            BottomNavItem(
                selected = page == tab.page,
                onClick = { onNavigate(tab.page) },
                iconRes = tab.icon,
                label = stringResource(tab.label),
                showNotificationDot = tab == MainTab.Settings && hasMessage,
            )
            // Search is an action on the current page and never takes over the selection.
            if (tab == MainTab.Store) {
                BottomNavItem(false, onSearch, R.drawable.ic_search, stringResource(R.string.nav_search))
            }
        }
    }
}

@Composable
private fun FloatingBottomTabs(
    page: AppPage,
    hasMessage: Boolean,
    onSearch: () -> Unit,
    onNavigate: (AppPage) -> Unit,
    backdrop: TabBackdrop?,
) {
    val haptics = LocalOpenNowHaptics.current
    val glass = glassEnabled
    Box(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 14.dp, vertical = 10.dp),
        contentAlignment = Alignment.Center) {
        Row(Modifier.widthIn(max = 520.dp).fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f).navigationCapsule(backdrop).padding(if (glass) 5.dp else 8.dp)) {
                val select: (AppPage) -> Unit = {
                    haptics?.play(HapticCue.Activate)
                    onNavigate(it)
                }
                if (glass) GlassTabs(page, hasMessage, select)
                else MaterialTabs(page, hasMessage, select)
            }
            Box(Modifier.size(64.dp).navigationCapsule(backdrop).tabFocus().clickable(role = Role.Button) {
                haptics?.play(HapticCue.Activate)
                onSearch()
            }, contentAlignment = Alignment.Center) {
                Icon(painterResource(R.drawable.ic_search), stringResource(R.string.nav_search),
                    Modifier.size(28.dp), tint = Color.White)
            }
        }
    }
}

@Composable
private fun MaterialTabs(page: AppPage, hasMessage: Boolean, onNavigate: (AppPage) -> Unit) {
    val accent = MaterialTheme.colorScheme.primary
    val selectedFill = lerp(Color.Black, accent, .36f)
    val selectedInk = lerp(accent, Color.White, .56f)
    Row(Modifier.fillMaxWidth().selectableGroup().height(IntrinsicSize.Min),
        verticalAlignment = Alignment.CenterVertically) {
        MainTab.entries.forEach { tab ->
            val selected = page == tab.page
            val ink = if (selected) selectedInk else Color(0xffcac4d0)
            // Give the leading icon its own share of the space on narrow phones.
            Box(Modifier.weight(if (selected) 1.36f else 1f).fillMaxHeight().heightIn(min = 48.dp)
                .tabFocus()
                .background(if (selected) selectedFill else Color.Transparent)
                .selectable(selected, role = Role.Tab) { onNavigate(tab.page) },
                contentAlignment = Alignment.Center) {
                Row(Modifier.padding(horizontal = 5.dp, vertical = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    if (selected) Icon(painterResource(tab.icon), null, Modifier.size(21.dp), tint = ink)
                    Text(stringResource(tab.label), color = ink, style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                if (tab == MainTab.Settings && hasMessage) {
                    NavigationNotificationDot(Modifier.align(Alignment.TopEnd).padding(top = 6.dp, end = 11.dp))
                }
            }
        }
    }
}

@Composable
private fun BoxScope.GlassTabs(page: AppPage, hasMessage: Boolean, onNavigate: (AppPage) -> Unit) {
    val active = MainTab.entries.indexOfFirst { it.page == page }
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val navigate by rememberUpdatedState(onNavigate)
    val haptics = LocalOpenNowHaptics.current
    val drag = remember(page) { mutableFloatStateOf(-1f) }
    val preview by remember(drag) { derivedStateOf { drag.floatValue.roundToInt() } }
    val dragging = preview >= 0
    val reduce = LocalReduceMotion.current
    val lift = animateFloatAsState(
        if (dragging) 1f else 0f,
        animationSpec = if (reduce) snap() else spring(stiffness = 640f),
        label = "glass-tab-lift",
    )
    val position = animateFloatAsState(
        if (dragging) preview.toFloat() else active.coerceAtLeast(0).toFloat(),
        animationSpec = if (LocalReduceMotion.current) snap() else spring(dampingRatio = .83f, stiffness = 520f),
        label = "glass-tab-position",
    )
    val tint = MaterialTheme.colorScheme.primary
    if (active >= 0) {
        // Offset in layout so the icon and text trees don't recompose on every frame.
        BoxWithConstraints(Modifier.matchParentSize()) {
            val tabWidth = constraints.maxWidth.toFloat() / MainTab.entries.size
            Box(Modifier.fillMaxHeight().fillMaxWidth(1f / MainTab.entries.size)
                .offset {
                    val index = drag.floatValue.takeIf { it >= 0f } ?: position.value
                    IntOffset((tabWidth * index).roundToInt(), 0)
                }
                .graphicsLayer {
                    scaleX = 1f + .07f * lift.value
                    scaleY = 1f + .12f * lift.value
                }
                .background(Color.Black.copy(alpha = .40f), CircleShape)
                .then(if (dragging) Modifier.background(Color.White.copy(alpha = .16f), CircleShape)
                    .border(1.dp, Color.White.copy(alpha = .3f), CircleShape) else Modifier))
        }
    }
    Row(Modifier.fillMaxWidth().selectableGroup().height(IntrinsicSize.Min)
        .pointerInput(page, rtl) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                val hold = awaitLongPressOrCancellation(down.id) ?: return@awaitEachGesture
                val count = MainTab.entries.size
                fun track(x: Float) {
                    val logicalX = if (rtl) size.width - x else x
                    val index = (logicalX * count / size.width - .5f).coerceIn(0f, count - 1f)
                    if (index.roundToInt() != drag.floatValue.roundToInt()) haptics?.play(HapticCue.FocusMove)
                    drag.floatValue = index
                }
                track(hold.position.x)
                try {
                    while (true) {
                        // Claim the release before a child can also interpret it as a tap.
                        val event = awaitPointerEvent(PointerEventPass.Initial)
                        val change = event.changes.singleOrNull() ?: break
                        if (change.id != hold.id || change.isConsumed) break
                        change.consume()
                        if (change.position.y !in -size.height.toFloat()..size.height * 2f) break
                        track(change.position.x)
                        if (!change.pressed) {
                            val target = MainTab.entries[drag.floatValue.roundToInt()].page
                            if (target != page) navigate(target)
                            break
                        }
                    }
                } finally {
                    drag.floatValue = -1f
                }
            }
        }) {
        MainTab.entries.forEach { tab ->
            val selected = tab.page == page
            val highlighted = if (dragging) preview == tab.ordinal else selected
            val ink = if (highlighted) tint else Color.White
            Column(
                Modifier.weight(1f).fillMaxHeight().heightIn(min = 54.dp)
                    .tabFocus()
                    .selectable(selected, role = Role.Tab) {
                        onNavigate(tab.page)
                    }.padding(vertical = 5.dp, horizontal = 3.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(1.dp, Alignment.CenterVertically),
            ) {
                Box {
                    Icon(painterResource(tab.icon), null, Modifier.size(25.dp), tint = ink)
                    if (tab == MainTab.Settings && hasMessage) {
                        NavigationNotificationDot(Modifier.align(Alignment.TopEnd).offset(x = 4.dp))
                    }
                }
                Text(stringResource(tab.label), color = ink, style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** The field replaces the tab strip so Scaffold reserves the IME and field height together. */
@Composable
internal fun GlassSearchBar(
    target: SearchTarget,
    query: String,
    searching: Boolean,
    onQueryChange: (String) -> Unit,
    onClose: () -> Unit,
) {
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    val reduce = LocalReduceMotion.current
    val expansion = remember { Animatable(if (reduce) 1f else 0f) }
    val dismiss = {
        keyboard?.hide()
        onClose()
    }
    BackHandler(onBack = dismiss)
    // On modern edge-to-edge windows the IME inset moves the bar. Suppress Android's
    // simultaneous focus pan while it animates, then restore the host's original mode.
    val window = LocalActivity.current?.window
    if (window != null && Build.VERSION.SDK_INT >= 30) {
        DisposableEffect(window) {
            val original = window.attributes.softInputMode
            val flags = original and WindowManager.LayoutParams.SOFT_INPUT_MASK_ADJUST.inv()
            window.setSoftInputMode(flags or WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING)
            onDispose { window.setSoftInputMode(original) }
        }
    }
    Box(Modifier.fillMaxWidth().navigationBarsPadding().imePadding()
        .padding(horizontal = 14.dp, vertical = 8.dp), contentAlignment = Alignment.Center) {
        BoxWithConstraints(Modifier.widthIn(max = 520.dp).fillMaxWidth().clip(CircleShape)) {
            LaunchedEffect(target) {
                focus.requestFocus()
                keyboard?.show()
                if (!reduce) expansion.animateTo(1f, tween(230))
            }
            val width = constraints.maxWidth
            Row(Modifier.fillMaxWidth().offset {
                IntOffset(((width - 64.dp.roundToPx()) * (1f - expansion.value)).roundToInt(), 0)
            }, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                NativeSearchField(
                    query = query,
                    onQueryChange = onQueryChange,
                    placeholder = stringResource(when (target) {
                        SearchTarget.Store -> R.string.search_games
                        SearchTarget.Library -> R.string.nav_library
                        SearchTarget.Settings -> R.string.search_settings
                    }),
                    searching = searching,
                    modifier = Modifier.weight(1f).navigationCapsule(null),
                    focusRequester = focus,
                    embedded = true,
                )
                IconButton(onClick = dismiss, modifier = Modifier.size(56.dp).navigationCapsule(null)) {
                    Icon(painterResource(R.drawable.ic_clear), stringResource(R.string.action_close), tint = Color.White)
                }
            }
        }
    }
}

@Composable
private fun Modifier.tabFocus(): Modifier {
    var focused by remember { mutableStateOf(false) }
    return onFocusChanged { focused = it.isFocused }
        .then(if (focused) Modifier.border(2.dp, Color.White, CircleShape) else Modifier)
        .clip(CircleShape)
}

@Composable
internal fun Modifier.navigationCapsule(backdrop: TabBackdrop?): Modifier {
    if (!glassEnabled) return clip(CircleShape).background(Color(0xff1d1b20))
    val base = if (LocalLightweightUi.current) this else shadow(9.dp, CircleShape, clip = false)
    return base.glassSurface(CircleShape, backdrop, prominent = true)
}

/** Shared tint for navigation and catalog controls. Only stationary controls sample artwork. */
@Composable
internal fun Modifier.glassSurface(
    shape: Shape,
    backdrop: TabBackdrop? = null,
    prominent: Boolean = false,
): Modifier {
    if (!glassEnabled) return this
    val light = LocalLightweightUi.current
    val fill = remember(light) {
        Brush.verticalGradient(listOf(
            if (light) Color(0xeb303032) else Color(0xb8323234),
            if (light) Color(0xec202022) else Color(0xc01e1e20),
        ))
    }
    return glassEdge(shape, prominent = prominent)
        .magnifyBackdrop(backdrop)
        .background(fill)
}

// Reuse a wallpaper or hero image display list, never a scrolling list or the video surface.
internal class TabBackdrop(val layer: GraphicsLayer) {
    var origin by mutableStateOf(Offset.Zero)
}

@Composable
internal fun rememberTabBackdrop(visible: Boolean): TabBackdrop? {
    if (!visible || !glassEnabled || LocalLightweightUi.current || LocalReduceMotion.current || android.os.Build.VERSION.SDK_INT < 31) return null
    val layer = rememberGraphicsLayer()
    return remember(layer) { TabBackdrop(layer) }
}

internal fun Modifier.tabBackdropSource(backdrop: TabBackdrop?): Modifier {
    if (backdrop == null) return this
    return onGloballyPositioned { backdrop.origin = it.positionInRoot() }.drawWithContent {
        backdrop.layer.record { this@drawWithContent.drawContent() }
        drawLayer(backdrop.layer)
    }
}

@Composable
private fun Modifier.magnifyBackdrop(backdrop: TabBackdrop?): Modifier {
    if (backdrop == null) return this
    var origin by remember { mutableStateOf(Offset.Zero) }
    return onGloballyPositioned { origin = it.positionInRoot() }.drawBehind {
        val offset = backdrop.origin - origin
        scale(1.12f, 1.32f, center) {
            translate(offset.x, offset.y) { drawLayer(backdrop.layer) }
        }
    }
}
