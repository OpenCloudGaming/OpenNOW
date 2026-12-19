package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.material3.Surface
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.graphics.asAndroidBitmap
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

    @Test fun queueSelectorKeepsDefaultAndExplicitRoutingDistinct() {
        val now = System.currentTimeMillis()
        val zone = PrintedWasteZone(QueuePosition = 5, LastUpdated = now / 1000, Region = "EU")
        val region = StreamRegion("EU Central", "https://eu-central.cloudmatchbeta.nvidiagrid.net/")
        val state = OpenNowUiState(
            printedWasteQueue = PrintedWasteQueueSnapshot(mapOf("NP-FRK-07" to zone), now, android.os.SystemClock.elapsedRealtime()),
            printedWasteMapping = mapOf("NP-FRK-07" to PrintedWasteServerMappingEntry(title = region.name)),
            printedWastePings = mapOf(region.url to 18L),
            regions = listOf(region),
        )
        val launches = mutableListOf<String?>()
        compose.setContent {
            OpenNowTheme(state.settings, physicalControllerConnected = false) {
                PrintedWasteSelectorOverlay(onDismissRequest = {}) {
                    PrintedWasteSelectorContent(state, GameInfo(id = "sample", title = "Test Game"), {}, {},
                        { launches.add(it) }, {})
                }
            }
        }
        compose.onNodeWithText(compose.activity.getString(R.string.queue_best_route)).assertIsDisplayed()
        compose.onNode(hasText(region.name) and isSelected()).performScrollTo().assertIsDisplayed()
        capture("queue-picker")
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
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val state = androidx.compose.runtime.mutableStateOf(OpenNowUiState(
            streamStatus = "queue",
            queuePosition = 42,
            streamGame = GameInfo(id = "test", title = "Test Game",
                tvBannerUrl = "android.resource://${compose.activity.packageName}/${R.drawable.catalog_colorful_abstract_background}"),
        ))
        compose.setContent {
            OpenNowTheme(state.value.settings, physicalControllerConnected = false) {
                QueueLoadingScreen(state.value, model)
            }
        }
        val position = compose.onNodeWithContentDescription(compose.activity.getString(R.string.queue_position, 42))
        position.assertIsDisplayed()
        for (id in listOf(R.string.action_minimize, R.string.action_cancel)) {
            compose.onNodeWithText(compose.activity.getString(id)).assertIsDisplayed().assertHasClickAction()
        }
        capture("live-queue")
        compose.runOnIdle { state.value = state.value.copy(launchPhase = "Connecting stream") }
        position.assertDoesNotExist()
        compose.onNodeWithText(compose.activity.getString(R.string.queue_connecting_stream)).assertIsDisplayed()
    }
}
