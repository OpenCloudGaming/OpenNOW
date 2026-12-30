package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.material3.Surface
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.graphics.asAndroidBitmap
import com.opencloudgaming.opennow.xbox.XboxGamepad
import com.opencloudgaming.opennow.xbox.XboxInput
import com.opencloudgaming.opennow.xbox.XboxPlaytime
import com.opencloudgaming.opennow.xbox.XboxTimeRow
import org.junit.Rule
import org.junit.Test

class ExpressiveSectionsInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun configureOrientation() {
        if (androidx.test.platform.app.InstrumentationRegistry.getArguments().getString("landscape") == "true") {
            compose.activity.requestedOrientation = android.content.pm.ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
            compose.waitUntil(10_000) {
                compose.activity.resources.configuration.orientation == android.content.res.Configuration.ORIENTATION_LANDSCAPE
            }
        }
    }

    private fun capture(name: String, node: SemanticsNodeInteraction = compose.onRoot()) {
        if (androidx.test.platform.app.InstrumentationRegistry.getArguments().getString("capture") != "true") return
        val bitmap = node.captureToImage().asAndroidBitmap()
        java.io.File(compose.activity.getExternalFilesDir(null), "$name.png").outputStream().use {
            bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    @Test fun switchingFreshReportTabsKeepsEmptyResultsAndDoesNotRefresh() {
        val now = android.os.SystemClock.elapsedRealtime()
        var refreshes = 0
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                ExpressiveSection {
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        BugReportsSettings(AndroidPublishedBugsState(lastRefreshElapsedMs = now), { refreshes++ }, {}, {}, {}) {
                            BugReportThreadsSettings(
                                state = AndroidBugReportThreadsState(lastRefreshElapsedMs = now),
                                onReplyOpened = {}, onRefresh = { refreshes++ }, onNewReport = {},
                                onComment = { _, _, _, _ -> }, onClose = {}, onDelete = {},
                            )
                        }
                    }
                }
            }
        }
        repeat(2) {
            compose.onNodeWithText(compose.activity.getString(R.string.bug_report_inbox_title)).performClick().assertIsSelected()
            compose.onNodeWithText(compose.activity.getString(R.string.bug_report_inbox_empty_title)).assertIsDisplayed()
            compose.onNodeWithText(compose.activity.getString(R.string.published_bugs_title)).performClick().assertIsSelected()
            compose.onNodeWithText(compose.activity.getString(R.string.published_bugs_empty_title)).assertIsDisplayed()
        }
        compose.runOnIdle { check(refreshes == 0) }
    }

    @Test fun stylePickerUpdatesSelectionAndSettingsGroupsStayJoined() {
        val settings = androidx.compose.runtime.mutableStateOf(AppSettings(nerdCatalogBackground = true))
        compose.setContent {
            OpenNowTheme(settings.value, physicalControllerConnected = false) {
                androidx.compose.foundation.layout.BoxWithConstraints {
                    CatalogWallpaperBackdrop(settings.value, false, maxWidth, maxHeight)
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        InterfaceStylePicker(settings.value, unlocked = true) { settings.value = it }
                        SettingsNavigation(
                            state = OpenNowUiState(settings = settings.value),
                            categories = SettingsCategory.entries,
                            onSelectCategory = {}, onOpenSearch = {},
                        )
                    }
                }
            }
        }
        for (style in InterfaceStyle.entries) {
            compose.onNodeWithText(compose.activity.getString(style.label)).performClick().assertIsSelected()
            compose.runOnIdle { check(settings.value.interfaceStyle == style) }
            capture("style-" + style.name)
        }
        fun row(id: Int) = compose.onNode(hasText(compose.activity.getString(id)) and hasClickAction())
            .fetchSemanticsNode().boundsInRoot
        compose.onNodeWithText(compose.activity.getString(R.string.settings_category_input)).performScrollTo()
        val gap = row(R.string.settings_category_input).top - row(R.string.settings_category_recording).bottom
        check(gap in 0f..with(compose.density) { 1.dp.toPx() + 1f }) { "Row gap was $gap px" }
    }

    @Test fun settingsSearchAndAccountAreReachableInBothLayouts() {
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val state = OpenNowUiState(savedAccounts = listOf(SavedAccount("sample", "Test Player")))
        var searches = 0
        compose.setContent {
            OpenNowTheme(state.settings, physicalControllerConnected = false) {
                Surface(color = Background) {
                    SettingsScreen(state, model, false, false, "", 0, {}, {}, { searches++ })
                }
            }
        }
        val search = compose.onNodeWithContentDescription(compose.activity.getString(R.string.search_settings))
        search.assertIsDisplayed().performClick()
        compose.runOnIdle { check(searches == 1) }
        val account = compose.onNode(hasText("Test Player") and hasClickAction())
        account.performScrollTo().assertIsDisplayed()
        capture("settings")
        account.performClick()
        compose.onNodeWithText(compose.activity.getString(R.string.account_add)).performScrollTo().assertIsDisplayed()
    }

    @Test fun glassStreamSettingsShowQualityVideoAndConnection() {
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val settings = AppSettings().withInterfaceStyle(InterfaceStyle.LiquidGlass)
        compose.setContent {
            OpenNowTheme(settings, false) {
                CompositionLocalProvider(LocalLightweightUi provides false) {
                    Surface(color = Background) {
                        MainShell(OpenNowUiState(settings = settings, page = AppPage.Settings, appearanceCustomizationUnlocked = true),
                            model, TopBarMusicControl(false, false, false, {}), {})
                    }
                }
            }
        }
        fun label(id: Int) = compose.onNodeWithText(compose.activity.getString(id))
        capture("glass-settings")
        val quality = compose.activity.getString(R.string.settings_section_stream_quality)
        if (compose.onAllNodesWithText(quality).fetchSemanticsNodes().isEmpty()) {
            label(R.string.settings_category_stream).performScrollTo().performClick()
        }
        label(R.string.settings_section_stream_quality).assertIsDisplayed()
        capture("glass-quality")
        label(R.string.settings_video_output).performScrollTo().assertIsDisplayed()
        capture("glass-video")
        val proxyHint = compose.activity.getString(R.string.settings_session_proxy_hint)
        compose.onNodeWithText(proxyHint).performScrollTo()
        val clearance = with(compose.density) { 36.dp.toPx() }
        compose.onNode(hasScrollAction() and hasAnyDescendant(hasText(proxyHint)))
            .performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, clearance) }
        compose.onNodeWithText(proxyHint).assertIsDisplayed()
        capture("glass-connection")
    }

    @Test fun generalSettingsKeepLanguageAndDataActionsReachable() {
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                Surface(color = Background) {
                    SettingsScreen(OpenNowUiState(), model, false, false, "", 0, {}, {}, {})
                }
            }
        }
        compose.onNodeWithText(compose.activity.getString(R.string.settings_category_general)).performScrollTo().performClick()
        compose.onNodeWithText(compose.activity.getString(R.string.settings_app_language)).assertIsDisplayed()
        capture("general")
        compose.onNodeWithText(compose.activity.getString(R.string.settings_reset_settings)).performScrollTo().assertIsDisplayed()
        capture("data")
    }

    @Test fun screenshotViewerPagesAndHidesControls() {
        val base = "android.resource://${compose.activity.packageName}/"
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                FullscreenScreenshotViewer(listOf(base + R.drawable.catalog_colorful_abstract_background, base + R.drawable.catalog_default_background), 0, 1920, {})
            }
        }
        compose.onNodeWithText("1 / 2").assertIsDisplayed()
        compose.onNodeWithContentDescription("Next screenshot").performClick()
        compose.onNodeWithText("2 / 2").assertIsDisplayed()
        val dialog = compose.onNode(isDialog())
        dialog.performTouchInput { swipeRight() }
        compose.onNodeWithText("1 / 2").assertIsDisplayed()
        capture("viewer", dialog)
        dialog.performTouchInput { click() }
        compose.onNodeWithText("1 / 2").assertDoesNotExist()
        dialog.performTouchInput { click() }
        compose.onNodeWithText("1 / 2").assertIsDisplayed()
    }

    @Test fun darkCommunityTitle() {
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                Surface(color = Background) { ExpressiveSection { DiscordCommunityLink("Community support") } }
            }
        }
        val title = compose.onNodeWithText(compose.activity.getString(R.string.discord_community_title))
        val pixels = title.captureToImage().toPixelMap()
        check((0 until pixels.width).any { x -> (0 until pixels.height).any { y -> pixels[x, y].luminance() > .6f } })
        capture("community")
    }

    @Test fun glassCatalogKeepsFavoritesAccessibleAcrossPages() {
        val model = compose.runOnIdle {
            compose.activity.enableEdgeToEdge()
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val page = androidx.compose.runtime.mutableStateOf(AppPage.Home)
        val settings = AppSettings(
            nerdCatalogBackground = true, showFavoriteIconOnGameCards = true,
            favoriteGameIds = listOf("0"), localAppsEnabled = true,
            localAppPackageNames = listOf(compose.activity.packageName),
        ).withInterfaceStyle(InterfaceStyle.LiquidGlass)
        val games = List(12) { index ->
            val res = if (index % 2 == 0) R.drawable.catalog_colorful_abstract_background else R.drawable.catalog_default_background
            val art = "android.resource://${compose.activity.packageName}/$res"
            GameInfo(id = "$index", title = "Game $index", imageUrl = art, tvBannerUrl = art)
        }
        compose.setContent {
            val state = OpenNowUiState(
                // One featured game keeps the hero visible without auto-advancing the
                // carousel forever under Compose's test clock on full-motion devices.
                settings = settings, page = page.value, games = games, newlyAddedGames = listOf(games[1]),
                libraryGames = games, adPolicy = null, appearanceCustomizationUnlocked = true,
            )
            OpenNowTheme(settings, false) {
                MainShell(state, model, TopBarMusicControl(false, false, false, {}), {})
            }
        }
        val save = compose.activity.getString(R.string.action_save)
        val saved = compose.activity.getString(R.string.action_saved)
        compose.onAllNodesWithContentDescription(save).onFirst().assertIsDisplayed().assertHasClickAction()
        capture("glass-store")
        compose.runOnIdle { page.value = AppPage.Library }
        compose.onNodeWithContentDescription(saved).assertIsDisplayed().assertHasClickAction()
        capture("glass-library")
        val filter = compose.activity.getString(R.string.catalog_sort_filter)
        compose.onNodeWithContentDescription(filter).performClick()
        compose.onNodeWithText(filter).assertIsDisplayed()
        capture("glass-filters", compose.onNode(isDialog()))
        compose.onNodeWithText(compose.activity.getString(R.string.stream_panel_done)).performClick()
        compose.onNodeWithContentDescription(saved).assertIsDisplayed()
    }

    @Test fun gameDetailsReplacesTabsUntilDismissed() {
        val model = compose.runOnIdle {
            compose.activity.enableEdgeToEdge()
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val base = "android.resource://${compose.activity.packageName}/"
        val artwork = base + R.drawable.catalog_colorful_abstract_background
        val game = GameInfo(
            id = "sample", title = "Example Game", publisherName = "Test Studio",
            genres = listOf("Simulation", "Strategy"), tvBannerUrl = artwork, imageUrl = artwork,
            screenshotUrls = listOf(base + R.drawable.catalog_default_background, artwork),
            description = "Build a city and manage your growing kingdom. ".repeat(12),
            variants = listOf(GameVariant("steam", "STEAM"), GameVariant("xbox", "XBOX")),
        )
        val opened = androidx.compose.runtime.mutableStateOf(true)
        val settings = AppSettings(nerdCatalogBackground = true).withInterfaceStyle(InterfaceStyle.LiquidGlass)
        compose.setContent {
            val state = OpenNowUiState(
                settings = settings, page = AppPage.Home, games = listOf(game),
                selectedGame = if (opened.value) game else null,
                adPolicy = null, appearanceCustomizationUnlocked = true,
            )
            OpenNowTheme(settings, false) {
                MainShell(state, model, TopBarMusicControl(false, false, false, {}), {})
            }
        }
        fun label(id: Int) = compose.activity.getString(id)
        val settingsTab = compose.onNode(hasText(label(R.string.nav_settings)) and SemanticsMatcher.expectValue(
            androidx.compose.ui.semantics.SemanticsProperties.Role, androidx.compose.ui.semantics.Role.Tab))
        settingsTab.assertDoesNotExist()
        val actions = compose.onNodeWithContentDescription(label(R.string.game_more_actions)).assertIsDisplayed()
        capture("details-edge")
        val description = compose.onNodeWithText(label(R.string.catalog_description)).performScrollTo().assertIsDisplayed()
        check(description.fetchSemanticsNode().boundsInRoot.bottom < actions.fetchSemanticsNode().boundsInRoot.top)
        compose.runOnIdle { opened.value = false }
        settingsTab.assertIsDisplayed()
        capture("glass-chrome")
    }

    @Test fun gameGenreLabels() {
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                GameDetailsSheet(
                    game = GameInfo(id = "sample", title = "Example Game", genres = listOf("Action", "Adventure", "Strategy"),
                        variants = listOf(GameVariant("steam", "STEAM"))),
                    favorite = false, defaultVariantId = null, fullScreen = false,
                    safeAreaPadding = 0.dp,
                    onPlay = {}, onChooseStore = {}, onFavorite = {}, connectedTvName = null,
                    onPlayOnTv = {}, onDismiss = {},
                )
            }
        }
        compose.onNodeWithText("Adventure").assertIsDisplayed()
        capture("genres")
    }

    @Test fun storeSelectorContinuesWithTheChosenStoreAndSavesIt() {
        val game = GameInfo(id = "sample", title = "Test Game",
            variants = listOf(GameVariant("steam", "STEAM"), GameVariant("xbox", "XBOX")))
        var saved: String? = null
        var launched: String? = null
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                StoreLaunchSelector(game, "steam", { _, variant -> launched = variant.id },
                    { _, variant -> saved = variant }, {})
            }
        }
        compose.onNodeWithText("Steam").assertIsSelected()
        compose.onNodeWithText("Xbox").performScrollTo().performClick().assertIsSelected()
        capture("store-picker")
        compose.onNodeWithText(compose.activity.getString(R.string.action_continue)).performClick()
        compose.runOnIdle { check(saved == "xbox" && launched == "xbox") }
    }

    @Test fun glassQueueSelectorBlocksTheBackdrop() {
        checkQueueSelector(InterfaceStyle.LiquidGlass)
    }

    @Test fun queueSelectorKeepsDefaultAndExplicitRoutingDistinct() {
        checkQueueSelector(InterfaceStyle.Material3)
    }

    private fun checkQueueSelector(style: InterfaceStyle) {
        val background = mutableStateOf(Color.White)
        val now = System.currentTimeMillis()
        val zone = PrintedWasteZone(QueuePosition = 5, LastUpdated = now / 1000, Region = "EU")
        val region = StreamRegion("EU Central", "https://eu-central.cloudmatchbeta.nvidiagrid.net/")
        val state = OpenNowUiState(
            settings = AppSettings().withInterfaceStyle(style),
            printedWasteQueue = PrintedWasteQueueSnapshot(mapOf("NP-FRK-07" to zone), now, android.os.SystemClock.elapsedRealtime()),
            printedWasteMapping = mapOf("NP-FRK-07" to PrintedWasteServerMappingEntry(title = region.name)),
            printedWastePings = mapOf(region.url to 18L),
            regions = listOf(region),
        )
        val launches = mutableListOf<String?>()
        compose.setContent {
            OpenNowTheme(state.settings, physicalControllerConnected = false) {
                Box(Modifier.fillMaxSize().background(background.value)) {
                    PrintedWasteSelectorOverlay(onDismissRequest = {}) {
                        PrintedWasteSelectorContent(state, GameInfo(id = "sample", title = "Test Game"), {}, {},
                            { launches.add(it) }, {})
                    }
                }
            }
        }
        compose.onNodeWithText(compose.activity.getString(R.string.queue_best_route)).assertIsDisplayed()
        val selected = compose.onNode(hasText(region.name) and isSelected()).performScrollTo().assertIsDisplayed()
        if (style == InterfaceStyle.LiquidGlass) {
            // The empty gutter beside the server row exposes the selector fill in both layouts.
            val row = selected.fetchSemanticsNode().boundsInRoot
            val x = row.right.toInt() + with(compose.density) { 6.dp.roundToPx() }
            fun panelPixel() = compose.onRoot().captureToImage().toPixelMap()[x, row.center.y.toInt()]
            val light = panelPixel()
            compose.runOnIdle { background.value = Color.Black }
            check(light == panelPixel()) { "Backdrop leaked through the queue selector" }
            capture("glass-queue-picker")
        } else {
            capture("queue-picker")
        }
        compose.onNodeWithText(compose.activity.getString(R.string.store_selector_default))
            .assertHeightIsAtLeast(52.dp).performClick()
        compose.onNodeWithText(compose.activity.getString(R.string.action_launch)).performClick()
        compose.runOnIdle { check(launches == listOf(null, region.url)) }
    }

    @Test fun glassKeepsSelectionWhileVideoSuppressesExtraEffects() {
        val settings = AppSettings().withInterfaceStyle(InterfaceStyle.LiquidGlass)
        val streaming = androidx.compose.runtime.mutableStateOf(false)
        val profile = RuntimeCodecReport(emptyList(), "test", androidTvProfile = false, lowPowerGpuProfile = true)
        compose.setContent {
            OpenNowTheme(settings, false, runtimeCodecReport = if (streaming.value) null else profile,
                prioritizeStream = streaming.value) {
                check(LocalLightweightUi.current)
                check(com.opencloudgaming.opennow.ui.theme.LocalReduceMotion.current)
                if (streaming.value) check(com.opencloudgaming.opennow.ui.theme.LocalReduceForegroundMotion.current)
                InterfaceStylePicker(settings, unlocked = true) {}
            }
        }
        val glass = compose.onNodeWithText(compose.activity.getString(R.string.interface_liquid_glass))
        glass.assertIsSelected()
        compose.runOnIdle { streaming.value = true }
        glass.assertIsSelected()
    }

    @androidx.test.filters.SdkSuppress(minSdkVersion = 26)
    @Test fun glassStreamControlsKeepActionsAndTransparency() {
        val settings = AppSettings().withInterfaceStyle(InterfaceStyle.LiquidGlass)
        val background = mutableStateOf(0f)
        val panel = mutableStateOf(false)
        val exiting = mutableStateOf(false)
        compose.setContent {
            OpenNowTheme(settings, physicalControllerConnected = false, prioritizeStream = true) {
                check(LocalLightweightUi.current && rememberTabBackdrop(true) == null)
                Box(Modifier.fillMaxSize().background(Color(0xff36466a)), contentAlignment = Alignment.Center) {
                    when {
                        exiting.value -> StreamExitConfirmation("Test game", { exiting.value = false }, { error("Unexpected exit") })
                        panel.value -> StreamPanelFrame("Test game", "60 FPS", StreamControlsPage.Main,
                            onBack = {}, onClose = { panel.value = false }, onButtonTone = {}) { _, _ ->
                            item { StreamAudioRow(audioMuted = false) {} }
                            item { StreamStatusBarRow(settings, statsVisible = true) {} }
                            item { StreamExitButton(Modifier.fillMaxWidth()) { exiting.value = true } }
                        }
                        else -> StreamStatsPill(
                            streamStats = StreamRuntimeStats(), streamSettings = settings.stream,
                            style = StreamStatsStyle.Compact,
                            metrics = StreamStatsMetrics(fps = false, ping = false, battery = false, connection = false),
                            sessionStartBatteryPercent = null, sessionStartedAtMs = 0, sessionNowMs = 0,
                            backgroundAlpha = background.value, serverLocation = null,
                            keyboardButtonEnabled = true, onKeyboardOpen = {},
                            modifier = Modifier.testTag("stats"), preview = true,
                        )
                    }
                }
            }
        }
        // The top edge must disappear along with the fill when the player turns it off.
        fun hasBackground(): Boolean {
            val pixels = compose.onNodeWithTag("stats").captureToImage().toPixelMap()
            return (0 until pixels.height / 5).any { pixels[pixels.width / 2, it] != pixels[0, 0] }
        }
        check(!hasBackground())
        compose.runOnIdle { background.value = .6f }
        check(hasBackground())
        compose.runOnIdle { panel.value = true }
        fun label(id: Int) = compose.onNodeWithText(compose.activity.getString(id))
        fun action(id: Int) = compose.onNodeWithContentDescription(compose.activity.getString(id))
        action(R.string.stream_panel_expand).performClick()
        action(R.string.stream_panel_collapse).performClick()
        capture("glass-panel")
        val exit = label(R.string.stream_panel_exit).performScrollTo()
        val list = compose.onNode(hasScrollToIndexAction()).fetchSemanticsNode().boundsInRoot
        check(list.bottom - exit.fetchSemanticsNode().boundsInRoot.bottom <= with(compose.density) { 24.dp.toPx() })
        exit.performClick()
        capture("glass-exit")
        val buttons = listOf(R.string.stream_exit_keep_playing, R.string.stream_exit_confirm).map { id ->
            val button = label(id).assertIsDisplayed()
            val layouts = mutableListOf<TextLayoutResult>()
            button.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
            val layout = layouts.single()
            check(!layout.hasVisualOverflow) {
                "Clipped exit action ${compose.activity.getString(id)}: ${layout.size} vs " +
                    "${layout.multiParagraph.width}x${layout.multiParagraph.height}, lines=${layout.lineCount}"
            }
            button.fetchSemanticsNode().boundsInRoot
        }
        check(buttons.maxOf { it.right } - buttons.minOf { it.left } <= with(compose.density) { 440.dp.toPx() })
        label(R.string.stream_exit_keep_playing).performClick()
        label(R.string.stream_panel_done).performClick()
        compose.onNodeWithTag("stats").assertIsDisplayed()
    }

    @Test fun glassTvExitKeepsDpadFocusOnActions() {
        val settings = AppSettings().withInterfaceStyle(InterfaceStyle.LiquidGlass)
        val visible = mutableStateOf(true)
        compose.setContent {
            val input = LocalInputModeManager.current
            SideEffect { input.requestInputMode(InputMode.Keyboard) }
            OpenNowTheme(settings, physicalControllerConnected = true, prioritizeStream = true, androidTvProfile = true) {
                CompositionLocalProvider(LocalControllerFocusEnabled provides true, LocalLayoutDirection provides LayoutDirection.Ltr) {
                    Box(Modifier.fillMaxSize()) {
                        Button(onClick = { error("Focus escaped into the stream") }, modifier = Modifier.align(Alignment.TopCenter)) {
                            androidx.compose.material3.Text("Background")
                        }
                        if (visible.value) StreamExitConfirmation("Test game",
                            onKeepPlaying = { visible.value = false }, onExit = { error("Unexpected exit") })
                    }
                }
            }
        }
        compose.mainClock.advanceTimeBy(160)
        val keep = compose.onNodeWithText(compose.activity.getString(R.string.stream_exit_keep_playing))
        val exit = compose.onNodeWithText(compose.activity.getString(R.string.stream_exit_confirm))
        keep.assertIsFocused().performKeyInput { pressKey(Key.DirectionUp) }
        keep.assertIsFocused().performKeyInput { pressKey(Key.DirectionRight) }
        exit.assertIsFocused().performKeyInput { pressKey(Key.DirectionLeft) }
        keep.assertIsFocused().performKeyInput { pressKey(Key.DirectionCenter) }
        exit.assertDoesNotExist()
        compose.runOnIdle { check(!visible.value) }
    }

    @Test fun streamOverlaysHonorReducedMotion() {
        val menu = mutableStateOf(true)
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false, prioritizeStream = true) {
                Box(Modifier.fillMaxSize()) {
                    AnimatedStreamMenu(menu.value, Modifier.align(Alignment.TopStart)) {
                        Box(Modifier.size(48.dp).testTag("menu"))
                    }
                    if (!menu.value) AnimatedLaunchOverlay(Modifier.align(Alignment.TopStart)) {
                        Box(Modifier.size(48.dp).testTag("exit"))
                    }
                }
            }
        }
        compose.onNodeWithTag("menu").assertIsDisplayed()
        compose.mainClock.autoAdvance = false
        try {
            compose.runOnIdle { menu.value = false }
            compose.mainClock.advanceTimeByFrame()
            compose.onNodeWithTag("menu").assertDoesNotExist()
            compose.onNodeWithTag("exit").assertIsDisplayed().assertTopPositionInRootIsEqualTo(0.dp)
        } finally {
            compose.mainClock.autoAdvance = true
        }
    }

    @Test fun glassMenusAndInputDialogStayInteractive() {
        val settings = AppSettings().withInterfaceStyle(InterfaceStyle.LiquidGlass)
        val selected = mutableStateOf("Auto")
        val prompt = mutableStateOf(false)
        val choices = mutableListOf<Boolean>()
        compose.setContent {
            OpenNowTheme(settings, physicalControllerConnected = false) {
                Box(Modifier.fillMaxSize().background(Background).glassBackdrop().padding(16.dp)) {
                    ChoiceRow("Codec", listOf("Auto", "H.264", "H.265", "AV1"), selected.value) {
                        selected.value = it
                        prompt.value = true
                    }
                    if (prompt.value) StreamLaunchInputModeDialog(
                        keyboardMouseConnected = false, websiteClientMode = false,
                        onNativeTouch = { choices.add(it); prompt.value = false },
                        onController = { error("Unexpected controller selection") }, onDismiss = {},
                    )
                }
            }
        }
        compose.onNodeWithText("Codec").performClick()
        val option = compose.onNode(hasText("H.265") and hasAnyAncestor(isPopup()))
        option.assertIsDisplayed()
        if (androidx.test.platform.app.InstrumentationRegistry.getArguments().getString("capture") == "true") {
            val screenshot = androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()
            java.io.File(compose.activity.getExternalFilesDir(null), "glass-menu.png").outputStream().use {
                screenshot.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
            }
        }
        option.performClick()
        compose.onNode(isPopup()).assertDoesNotExist()
        capture("glass-input", compose.onNode(isDialog()))
        compose.onNodeWithText(compose.activity.getString(R.string.stream_input_remember_for_game)).performClick()
        compose.onNodeWithText(compose.activity.getString(R.string.stream_input_use_native_touch)).performClick()
        compose.onNode(isDialog()).assertDoesNotExist()
        compose.runOnIdle { check(choices == listOf(true) && selected.value == "H.265") }
    }

    @Test fun tabsPreservePageAndSearchAcrossStyles() {
        val page = androidx.compose.runtime.mutableStateOf(AppPage.Home)
        val style = androidx.compose.runtime.mutableStateOf(InterfaceStyle.Material3)
        val constrained = androidx.compose.runtime.mutableStateOf(false)
        var searches = 0
        compose.setContent {
            val settings = AppSettings(nerdCatalogBackground = true).withInterfaceStyle(style.value)
            val profile = if (constrained.value) RuntimeCodecReport(emptyList(), "test", false, true) else null
            OpenNowTheme(settings, false, profile) {
                BoxWithConstraints(Modifier.fillMaxSize()) {
                    val backdrop = rememberTabBackdrop(true)
                    if (constrained.value) check(backdrop == null)
                    CatalogWallpaperBackdrop(settings, false, maxWidth, maxHeight, Modifier.tabBackdropSource(backdrop))
                    Column(Modifier.fillMaxSize()) {
                        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp)) {
                            SettingsNavigation(OpenNowUiState(settings = settings), settingsCategories(false), {}, {})
                        }
                        AppBottomTabs(page.value, true, { searches++ }, { page.value = it }, backdrop)
                    }
                }
            }
        }
        fun label(id: Int) = compose.activity.getString(id)
        fun tab(id: Int) = compose.onNode(hasText(label(id)) and SemanticsMatcher.expectValue(
            androidx.compose.ui.semantics.SemanticsProperties.Role, androidx.compose.ui.semantics.Role.Tab))
        for (option in InterfaceStyle.entries) {
            compose.runOnIdle { style.value = option }
            for (title in listOf(R.string.nav_store, R.string.nav_library, R.string.nav_settings)) {
                tab(title).performClick().assertIsSelected()
            }
            compose.onNode(hasText(label(R.string.nav_search)) or hasContentDescription(label(R.string.nav_search)))
                .performClick()
            tab(R.string.nav_settings).assertIsSelected()
            // Hardware ripples run on Android's render thread, outside the Compose clock.
            if (androidx.test.platform.app.InstrumentationRegistry.getArguments().getString("capture") == "true") {
                android.os.SystemClock.sleep(550)
            }
            capture("tabs-" + option.name)
        }
        compose.runOnIdle {
            check(searches == 3)
            constrained.value = true
        }
        tab(R.string.nav_store).performClick().assertIsSelected()
        tab(R.string.nav_settings).performClick().assertIsSelected()
    }

    @Test fun glassDragCommitsOnceAndSearchOpensAboveKeyboard() {
        val page = androidx.compose.runtime.mutableStateOf(AppPage.Home)
        val searching = androidx.compose.runtime.mutableStateOf(false)
        val query = androidx.compose.runtime.mutableStateOf("")
        val destinations = mutableListOf<AppPage>()
        val settings = AppSettings(nerdCatalogBackground = true).withInterfaceStyle(InterfaceStyle.LiquidGlass)
        compose.runOnIdle {
            compose.activity.enableEdgeToEdge()
            compose.activity.window.setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
        }
        compose.setContent {
            OpenNowTheme(settings, false) {
                BoxWithConstraints(Modifier.fillMaxSize()) {
                    val backdrop = rememberTabBackdrop(true)
                    CatalogWallpaperBackdrop(settings, false, maxWidth, maxHeight, Modifier.tabBackdropSource(backdrop))
                    androidx.compose.material3.Scaffold(containerColor = androidx.compose.ui.graphics.Color.Transparent, bottomBar = {
                        if (searching.value) {
                            GlassSearchBar(SearchTarget.Settings, query.value, false, { query.value = it }) {
                                searching.value = false
                            }
                        } else {
                            AppBottomTabs(page.value, false, { searching.value = true }, {
                                destinations.add(it)
                                page.value = it
                            }, backdrop)
                        }
                    }) { insets ->
                        Column(Modifier.fillMaxSize().padding(insets).verticalScroll(rememberScrollState()).padding(16.dp)) {
                            SettingsNavigation(OpenNowUiState(settings = settings), settingsCategories(false), {}, {})
                        }
                    }
                }
            }
        }
        fun tab(id: Int) = compose.onNode(hasText(compose.activity.getString(id)) and SemanticsMatcher.expectValue(
            androidx.compose.ui.semantics.SemanticsProperties.Role, androidx.compose.ui.semantics.Role.Tab))
        val start = tab(R.string.nav_store).fetchSemanticsNode().boundsInRoot.center
        val end = tab(R.string.nav_settings).fetchSemanticsNode().boundsInRoot.center
        compose.onRoot().performTouchInput { down(start) }
        compose.mainClock.advanceTimeBy(android.view.ViewConfiguration.getLongPressTimeout().toLong() + 150)
        compose.onRoot().performTouchInput { moveTo(start + (end - start) * .68f) }
        compose.runOnIdle { check(destinations.isEmpty()) }
        capture("glass-drag")
        compose.onRoot().performTouchInput { moveTo(end); up() }
        tab(R.string.nav_settings).assertIsSelected()
        compose.runOnIdle { check(destinations == listOf(AppPage.Settings)) }
        compose.onNodeWithContentDescription(compose.activity.getString(R.string.nav_search)).performClick()
        val field = compose.onNode(hasSetTextAction())
        field.assertIsFocused().performTextInput("codec")
        field.assertTextContains("codec")
        compose.onNodeWithContentDescription(compose.activity.getString(R.string.search_clear)).performClick()
        field.assertIsFocused()
        if (androidx.test.platform.app.InstrumentationRegistry.getArguments().getString("capture") == "true") {
            val view = compose.activity.window.decorView
            val ime = androidx.core.view.WindowInsetsCompat.Type.ime()
            compose.waitUntil(6000) { androidx.core.view.ViewCompat.getRootWindowInsets(view)?.isVisible(ime) == true }
            android.os.SystemClock.sleep(600)
            val screenshot = androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()
            java.io.File(compose.activity.getExternalFilesDir(null), "glass-keyboard.png").outputStream().use {
                screenshot.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
            }
            val keyboardTop = compose.runOnIdle {
                view.height - requireNotNull(androidx.core.view.ViewCompat.getRootWindowInsets(view)).getInsets(ime).bottom
            }
            val close = compose.onNodeWithContentDescription(compose.activity.getString(R.string.action_close))
            val gap = keyboardTop - close.fetchSemanticsNode().boundsInWindow.bottom
            check(gap in 0f..with(compose.density) { 20.dp.toPx() }) { "Keyboard gap was $gap px" }
            capture("glass-search")
        }
        compose.onNodeWithContentDescription(compose.activity.getString(R.string.action_close)).performClick()
        field.assertDoesNotExist()
        tab(R.string.nav_settings).assertIsSelected()
    }

    @Test fun xboxQueueUsesSharedLoaderUntilVideoConnects() {
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val launch = PartnerLaunch(
            GameInfo(id = "xbox:test", title = "Test Game",
                tvBannerUrl = "android.resource://${compose.activity.packageName}/${R.drawable.catalog_colorful_abstract_background}"),
            PartnerLaunchStage.Waiting, waitingSinceMs = android.os.SystemClock.elapsedRealtime() - 41000,
        )
        val partner = PartnerPresentation(active = true,
            account = SavedAccount("player", "Player", providerCode = XBOX_PROVIDER_CODE),
            streamStatus = "queue", launch = launch)
        val screen = androidx.compose.runtime.mutableStateOf(partner)
        compose.setContent {
            val state = OpenNowUiState().withPartnerPresentation(screen.value)
            OpenNowTheme(state.settings, false) { QueueLoadingScreen(state, model) }
        }
        fun label(id: Int) = compose.onNodeWithText(compose.activity.getString(id))
        label(R.string.xbox_queue_waiting).assertIsDisplayed()
        label(R.string.action_minimize).assertIsDisplayed()
        label(R.string.action_cancel).assertIsDisplayed()
        capture("xbox-wait")
        compose.runOnIdle {
            screen.value = partner.copy(streamStatus = "connecting",
                launch = PartnerLaunch(launch.game, PartnerLaunchStage.Connecting))
        }
        label(R.string.queue_connecting_stream).assertIsDisplayed()
        label(R.string.action_minimize).assertDoesNotExist()
        label(R.string.action_cancel).assertIsDisplayed()
    }

    @Test fun xboxGamepadSendsSimultaneousTouchButtonsEvenWithDesktopInputSettings() {
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val settings = AppSettings(androidTouch = AndroidTouchSettings(enabled = false, keyboardModeEnabled = true))
        val input = XboxInput {}
        compose.setContent {
            OpenNowTheme(settings, false) {
                XboxGamepad(input, settings, "xbox:test", model, editing = false, allowInput = true)
            }
        }
        compose.onNodeWithText("WASD").assertDoesNotExist()
        for (label in listOf("A", "B", "X", "Y", "LT", "RT")) compose.onNodeWithText(label).assertIsDisplayed()
        capture("xbox-gamepad")
        val a = compose.onNodeWithText("A").fetchSemanticsNode().boundsInRoot.center
        val lt = compose.onNodeWithText("LT").fetchSemanticsNode().boundsInRoot.center
        val left = compose.onNodeWithTag("gamepad-stick-L").fetchSemanticsNode().boundsInRoot
        val right = compose.onNodeWithTag("gamepad-stick-R").fetchSemanticsNode().boundsInRoot
        compose.onRoot().performTouchInput {
            down(0, left.center)
            moveTo(0, left.center - Offset(0f, left.height / 4))
            down(1, right.center)
            moveTo(1, right.center + Offset(right.width / 4, 0f))
            down(2, a)
            down(3, lt)
        }
        compose.runOnIdle {
            val frame = input.pad.snapshot()
            check(frame.a && frame.leftTrigger == 1f && frame.leftThumbY < 0f && frame.rightThumbX > 0f) { frame }
        }
        compose.onRoot().performTouchInput {
            up(3)
            up(2)
            up(1)
            up(0)
        }
        compose.runOnIdle {
            val frame = input.pad.snapshot()
            check(!frame.a && frame.leftTrigger == 0f && frame.leftThumbY == 0f && frame.rightThumbX == 0f) { frame }
        }
    }

    @Test fun xboxMenuShowsServerTimeAndCanSwitchToTheGamepad() {
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val settings = AppSettings()
        val overlay = androidx.compose.runtime.mutableStateOf<PartnerOverlay?>(PartnerOverlay.Menu)
        val native = androidx.compose.runtime.mutableStateOf(true)
        compose.setContent {
            OpenNowTheme(settings, false) {
                Box(Modifier.fillMaxSize()) {
                    PartnerStreamOverlay(
                        "xbox:test", "Test Game", settings, settings.stream, false, StreamRuntimeStats(), model,
                        overlay.value, show = { overlay.value = it }, touchVisible = true, setTouchVisible = {},
                        setMuted = {}, openProviderMenu = {}, onExit = {}, keyboardAvailable = true,
                        nativeTouch = native.value, setNativeTouch = { native.value = it },
                        timerRow = { XboxTimeRow(XboxPlaytime(345, false, 0)) },
                    )
                }
            }
        }
        fun label(id: Int) = compose.onNodeWithText(compose.activity.getString(id))
        compose.onNodeWithText(compose.activity.getString(R.string.xbox_playtime_paused, "5:45")).assertIsDisplayed()
        label(R.string.stream_panel_keyboard).assertExists()
        capture("xbox-native-menu")
        label(R.string.controls_title).performScrollTo().performClick()
        label(R.string.controls_edit_layout).assertDoesNotExist()
        label(R.string.stream_input_use_native_touch).performClick()
        label(R.string.controls_edit_layout).assertExists()
        compose.runOnIdle { check(!native.value) }
    }

    @Test fun partnerMenuSupportsSharedActionsAndFiltersProviderControls() {
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val settings = AppSettings()
        val overlay = androidx.compose.runtime.mutableStateOf<PartnerOverlay?>(null)
        val xbox = androidx.compose.runtime.mutableStateOf(true)
        val phase = androidx.compose.runtime.mutableStateOf<StreamRecorderPhase?>(null)
        var screenshots = 0
        var exited = false
        compose.setContent {
            OpenNowTheme(settings, false) {
                Box(Modifier.fillMaxSize()) {
                    PartnerStreamOverlay(
                        if (xbox.value) "xbox:test" else "boosteroid:test", "Test Game", settings, settings.stream,
                        false, StreamRuntimeStats(fps = 60, pingMs = 28, resolution = "1920x1080"), model,
                        overlay.value, show = { overlay.value = it }, touchVisible = true, setTouchVisible = {},
                        setMuted = {}, openProviderMenu = {}, onExit = { exited = true },
                        capture = if (xbox.value) StreamCaptureActions(
                            recordingPhase = phase.value, screenshotEnabled = true, screenshotBusy = false,
                            onScreenshot = { screenshots++ },
                            onRecordingToggle = {
                                phase.value = if (phase.value == null) StreamRecorderPhase.Recording else null
                            },
                        ) else null,
                    )
                }
            }
        }
        fun label(id: Int) = compose.onNodeWithText(compose.activity.getString(id))
        compose.runOnIdle {
            val event = android.view.KeyEvent(0, 0, android.view.KeyEvent.ACTION_DOWN,
                android.view.KeyEvent.KEYCODE_G, 0,
                android.view.KeyEvent.META_CTRL_ON or android.view.KeyEvent.META_SHIFT_ON)
            check(NativeStreamInputRouter.dispatchKey(event))
        }
        label(R.string.xbox_guide).assertIsDisplayed()
        label(R.string.stream_panel_keyboard).assertDoesNotExist()
        capture("xbox-menu")
        label(R.string.stream_record_start).assertIsDisplayed().performClick()
        compose.onNodeWithContentDescription(compose.activity.getString(R.string.stream_record_active)).assertExists()
        label(R.string.stream_screenshot).assertIsDisplayed().performClick()
        compose.runOnIdle { check(screenshots == 1) }
        label(R.string.stream_record_stop).performClick()
        label(R.string.stream_record_start).assertIsDisplayed()
        label(R.string.xbox_screen_fit).performScrollTo()
        label(R.string.xbox_fit_bars).performClick()
        label(R.string.xbox_fit_stretch).assertIsDisplayed()
        label(R.string.xbox_fit_fill).assertIsDisplayed()
        label(R.string.xbox_fit_no_margins).performScrollTo().performClick()
        label(R.string.stream_panel_status_bar).performScrollTo().performClick()
        label(R.string.stream_statusbar_title).assertIsDisplayed()
        label(R.string.action_back).performClick()
        label(R.string.controls_title).performClick()
        label(R.string.controls_edit_layout).assertIsDisplayed()
        label(R.string.action_back).performClick()
        label(R.string.stream_panel_exit).performClick()
        label(R.string.stream_exit_keep_playing).performClick()
        compose.runOnIdle {
            check(!exited && overlay.value == null)
        }
        capture("xbox-hud")
        compose.runOnIdle {
            xbox.value = false
            overlay.value = PartnerOverlay.Menu
        }
        label(R.string.stream_panel_keyboard).assertIsDisplayed()
        label(R.string.xbox_guide).assertDoesNotExist()
        label(R.string.stream_record_start).assertDoesNotExist()
        label(R.string.stream_screenshot).assertDoesNotExist()
        val list = compose.onNode(hasScrollToIndexAction())
        list.performScrollToNode(hasText(compose.activity.getString(R.string.stream_panel_steam_menu)))
        label(R.string.stream_panel_steam_menu).assertIsDisplayed()
        label(R.string.stream_panel_stretch_to_fit).assertExists()
        label(R.string.xbox_screen_fit).assertDoesNotExist()
        list.performScrollToIndex(0)
        label(R.string.stream_panel_exit).performClick()
        label(R.string.stream_exit_confirm).performClick()
        compose.runOnIdle { check(exited) }
    }

    @Test fun defaultQueueKeepsClassicLayout() {
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val state = OpenNowUiState(
            settings = AppSettings().withInterfaceStyle(InterfaceStyle.Default),
            streamStatus = "queue", queuePosition = 42,
            streamGame = GameInfo(id = "test", title = "Test Game",
                tvBannerUrl = "android.resource://${compose.activity.packageName}/${R.drawable.catalog_colorful_abstract_background}"),
        )
        compose.setContent {
            OpenNowTheme(state.settings, false) { QueueLoadingScreen(state, model) }
        }
        compose.onNodeWithText("Test Game").assertIsDisplayed()
        compose.onNodeWithText(compose.activity.getString(R.string.queue_live_position)).assertDoesNotExist()
        compose.onNodeWithText(compose.activity.getString(R.string.action_minimize)).assertHasClickAction()
        compose.onNodeWithText(compose.activity.getString(R.string.action_cancel)).assertHasClickAction()
        capture("queue-classic")
    }

    @Test fun liveQueueShowsPositionAndClearsItWhenConnecting() {
        checkLiveQueue(InterfaceStyle.Material3, "live-queue")
    }

    @Test fun glassQueueAlignsPositionWithActionsAndClearsItWhenConnecting() {
        checkLiveQueue(InterfaceStyle.LiquidGlass, "glass-queue")
    }

    private fun checkLiveQueue(style: InterfaceStyle, screenshot: String) {
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val state = androidx.compose.runtime.mutableStateOf(OpenNowUiState(
            settings = AppSettings().withInterfaceStyle(style),
            streamStatus = "queue",
            queuePosition = 42,
            streamGame = GameInfo(id = "test", title = "Test Game",
                tvBannerUrl = "android.resource://${compose.activity.packageName}/${R.drawable.catalog_colorful_abstract_background}"),
        ))
        val loading = java.util.concurrent.atomic.AtomicInteger()
        compose.setContent {
            OpenNowTheme(state.value.settings, physicalControllerConnected = false) {
                CompositionLocalProvider(LocalImageLoadingTracker provides { delta -> loading.addAndGet(delta) }) {
                    Box(Modifier.fillMaxSize().background(Color.Black)) {
                        QueueLoadingScreen(state.value, model)
                    }
                }
            }
        }
        val position = compose.onNodeWithContentDescription(compose.activity.getString(R.string.queue_position, 42))
        position.assertIsDisplayed()
        val actions = listOf(R.string.action_minimize, R.string.action_cancel).map { id ->
            compose.onNodeWithText(compose.activity.getString(id)).assertIsDisplayed().assertHasClickAction()
                .fetchSemanticsNode().boundsInRoot
        }
        if (style == InterfaceStyle.LiquidGlass) {
            val row = position.fetchSemanticsNode().boundsInRoot
            org.junit.Assert.assertEquals(row.left, actions.minOf { it.left }, 1f)
            org.junit.Assert.assertEquals(row.right, actions.maxOf { it.right }, 1f)
        }
        compose.waitUntil(10_000) { loading.get() == 0 }
        capture(screenshot)
        compose.runOnIdle { state.value = state.value.copy(launchPhase = "Connecting stream") }
        position.assertDoesNotExist()
        compose.onNodeWithText(compose.activity.getString(R.string.queue_connecting_stream)).assertIsDisplayed()
        capture("$screenshot-connecting")
    }
}
