package com.opencloudgaming.opennow

import android.Manifest
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.gestures.BringIntoViewSpec
import androidx.compose.foundation.gestures.LocalBringIntoViewSpec
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Language
import androidx.compose.material.icons.rounded.Storage
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.Alignment
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.opencloudgaming.opennow.ui.controls.ControlActionRow
import com.opencloudgaming.opennow.ui.controls.ControlNavigationRow
import com.opencloudgaming.opennow.ui.controls.ControlSection
import com.opencloudgaming.opennow.ui.controls.LocalControlRowStyle
import com.opencloudgaming.opennow.ui.controls.LocalControlSectionStyle
import com.opencloudgaming.opennow.ui.controls.controlRowStyle
import com.opencloudgaming.opennow.ui.controls.controlSectionStyle
import com.opencloudgaming.opennow.ui.theme.LocalReduceMotion
import com.opencloudgaming.opennow.ui.theme.OpenNowPalette
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// Aliases onto the shared token layer — these used to be a byte-for-byte copy of the palette in
// OpenNowScreens.kt, which meant any colour change had to be made twice or the two would drift.
internal val SettingsPanel = OpenNowPalette.Panel
internal val SettingsPanelAlt = OpenNowPalette.PanelAlt
internal val SettingsText = OpenNowPalette.TextPrimary
internal val SettingsTextMuted = OpenNowPalette.TextMuted
internal val PHONE_NAV_RAIL_MAX_SMALLEST_WIDTH = 600.dp
internal val APP_NAV_RAIL_WIDTH = 80.dp
internal const val PHONE_ULTRAWIDE_MIN_STREAM_ASPECT = 2.2f
internal const val PHONE_ULTRAWIDE_MIN_VIEWPORT_ASPECT = 2.0f
internal val LocalSettingsControllerNavigationEnabled = androidx.compose.runtime.staticCompositionLocalOf { false }
private val SettingsFocusTopClearance = 16.dp
private val SettingsFocusBottomClearance = 40.dp

internal fun settingsFocusScrollDistance(
    itemOffsetPx: Float,
    itemSizePx: Float,
    containerSizePx: Float,
    topClearancePx: Float,
    bottomClearancePx: Float,
): Float {
    if (itemSizePx <= 0f || containerSizePx <= 0f || itemSizePx >= containerSizePx) return 0f
    val availableClearance = (containerSizePx - itemSizePx).coerceAtLeast(0f)
    val requestedClearance = topClearancePx.coerceAtLeast(0f) + bottomClearancePx.coerceAtLeast(0f)
    val clearanceScale = if (requestedClearance > availableClearance && requestedClearance > 0f) {
        availableClearance / requestedClearance
    } else {
        1f
    }
    val safeTop = topClearancePx.coerceAtLeast(0f) * clearanceScale
    val safeBottom = containerSizePx - bottomClearancePx.coerceAtLeast(0f) * clearanceScale
    val itemBottom = itemOffsetPx + itemSizePx
    return when {
        itemOffsetPx < safeTop -> itemOffsetPx - safeTop
        itemBottom > safeBottom -> itemBottom - safeBottom
        else -> 0f
    }
}

internal data class SettingsChoiceOption(val value: String, val label: String)
internal data class ChoiceMenuOption(
    val value: String,
    val label: String,
    val enabled: Boolean = true,
    val badge: String? = null,
)

internal data class AndroidCodecChoicePresentation(
    val effectiveCodec: VideoCodec,
    val options: List<ChoiceMenuOption>,
    val selectedLabel: String,
)

/** One codec availability presentation shared by Settings and first-run custom setup. */
internal fun androidCodecChoicePresentation(
    stream: StreamSettings,
    codecReport: RuntimeCodecReport?,
    comingSoonLabel: String,
    unavailableLabel: String,
): AndroidCodecChoicePresentation {
    val settingsAvailableStream = stream.withAndroidSettingsAvailability()
    val effectiveCodec = settingsAvailableStream.adjustedForDevice(codecReport).codec
    return AndroidCodecChoicePresentation(
        effectiveCodec = effectiveCodec,
        options = VideoCodec.entries.map { codec ->
            val launchUsable = codecReport
                ?.capabilities
                ?.firstOrNull { it.codec == codec }
                ?.streamingDecoderUsableForLaunch()
                ?: true
            val settingsAvailable = codec.availableForAndroidSettings()
            val available = settingsAvailable && launchUsable
            ChoiceMenuOption(
                value = codec.name,
                label = codec.name,
                enabled = available,
                badge = when {
                    available -> null
                    !settingsAvailable -> comingSoonLabel
                    else -> unavailableLabel
                },
            )
        },
        selectedLabel = if (effectiveCodec == stream.codec) {
            stream.codec.name
        } else {
            "${stream.codec.name} -> ${effectiveCodec.name}"
        },
    )
}

internal enum class SearchTarget {
    Store,
    Library,
    Settings,
}

internal data class LauncherBadge(
    val iconRes: Int,
    val name: String,
    val background: Color,
    val foreground: Color = SettingsText,
)

internal fun shouldEnableSettingsControllerNavigation(
    tvProfile: Boolean,
    controllerFamily: AndroidControllerFamily?,
    gamingHandheld: Boolean,
): Boolean = tvProfile || controllerFamily != null || gamingHandheld

private val keyboardLayoutOptions = listOf(
    SettingsChoiceOption("en-US", "English (US)"),
    SettingsChoiceOption("en-GB", "English (UK)"),
    SettingsChoiceOption("tr-TR", "Turkish Q"),
    SettingsChoiceOption("de-DE", "German"),
    SettingsChoiceOption("fr-FR", "French"),
    SettingsChoiceOption("es-ES", "Spanish"),
    SettingsChoiceOption("es-MX", "Spanish (Latin America)"),
    SettingsChoiceOption("it-IT", "Italian"),
    SettingsChoiceOption("pt-PT", "Portuguese (Portugal)"),
    SettingsChoiceOption("pt-BR", "Portuguese (Brazil)"),
    SettingsChoiceOption("pl-PL", "Polish"),
    SettingsChoiceOption("ru-RU", "Russian"),
    SettingsChoiceOption("ja-JP", "Japanese"),
    SettingsChoiceOption("ko-KR", "Korean"),
    SettingsChoiceOption("zh-CN", "Chinese (Simplified)"),
    SettingsChoiceOption("zh-TW", "Chinese (Traditional)"),
)

private val gameLanguageOptions = listOf(
    SettingsChoiceOption("en_US", "English (US)"),
    SettingsChoiceOption("en_GB", "English (UK)"),
    SettingsChoiceOption("de_DE", "Deutsch"),
    SettingsChoiceOption("fr_FR", "Français"),
    SettingsChoiceOption("es_ES", "Español (ES)"),
    SettingsChoiceOption("es_MX", "Español (MX)"),
    SettingsChoiceOption("it_IT", "Italiano"),
    SettingsChoiceOption("pt_PT", "Português (PT)"),
    SettingsChoiceOption("pt_BR", "Português (BR)"),
    SettingsChoiceOption("ru_RU", "Русский"),
    SettingsChoiceOption("pl_PL", "Polski"),
    SettingsChoiceOption("tr_TR", "Türkçe"),
    SettingsChoiceOption("ar_SA", "العربية"),
    SettingsChoiceOption("ja_JP", "日本語"),
    SettingsChoiceOption("ko_KR", "한국어"),
    SettingsChoiceOption("zh_CN", "简体中文"),
    SettingsChoiceOption("zh_TW", "繁體中文"),
    SettingsChoiceOption("th_TH", "ไทย"),
    SettingsChoiceOption("vi_VN", "Tiếng Việt"),
    SettingsChoiceOption("id_ID", "Bahasa Indonesia"),
    SettingsChoiceOption("cs_CZ", "Čeština"),
    SettingsChoiceOption("el_GR", "Ελληνικά"),
    SettingsChoiceOption("hu_HU", "Magyar"),
    SettingsChoiceOption("ro_RO", "Română"),
    SettingsChoiceOption("uk_UA", "Українська"),
    SettingsChoiceOption("nl_NL", "Nederlands"),
    SettingsChoiceOption("sv_SE", "Svenska"),
    SettingsChoiceOption("da_DK", "Dansk"),
    SettingsChoiceOption("fi_FI", "Suomi"),
    SettingsChoiceOption("no_NO", "Norsk"),
)

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun SettingsScreen(
    state: OpenNowUiState,
    viewModel: OpenNowViewModel,
    tvProfile: Boolean,
    searchRequested: Boolean,
    searchQuery: String,
    backRequestToken: Int,
    onSearchQueryChange: (String) -> Unit,
    onDetailRouteChange: (Boolean) -> Unit,
    onOpenSearch: () -> Unit,
    spacePresentation: Boolean = false,
    bottomSearch: Boolean = false,
) = BoxWithConstraints(Modifier.fillMaxSize()) {
    val landscape = !tvProfile && !spacePresentation && maxWidth > maxHeight &&
        LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE
    val split = landscape && maxWidth >= 520.dp
    val compact = landscape && maxHeight < 500.dp
    val railWidth = (maxWidth * 0.28f).coerceIn(176.dp, 260.dp)
    var showSessionProxyWarning by remember { mutableStateOf(false) }
    var selectedCategory by rememberSaveable { mutableStateOf<SettingsCategory?>(null) }
    // The default pane is implicit so rotating the landing page back restores the list.
    val displayedCategory = selectedCategory ?: SettingsCategory.Stream.takeIf { split }
    val landingScroll = rememberScrollState()
    val detailScroll = rememberScrollState()
    val searchScroll = rememberScrollState()
    val scrollState = when {
        searchQuery.isNotBlank() -> searchScroll
        displayedCategory == null -> landingScroll
        else -> detailScroll
    }
    val searchFocusRequester = remember { FocusRequester() }
    val detailFocusRequester = remember { FocusRequester() }
    val keyboardController = LocalSoftwareKeyboardController.current
    val controllerFamily = rememberPhysicalControllerFamily(enabled = true)
    val touchSettingsContext = LocalContext.current
    val gamingHandheld = remember { isGamingHandheldDevice() }
    val controllerNavigationEnabled = shouldEnableSettingsControllerNavigation(
        tvProfile = tvProfile,
        controllerFamily = controllerFamily,
        gamingHandheld = gamingHandheld,
    )
    val showSearch = searchRequested || searchQuery.isNotBlank()
    val categories = remember(state.settings.developerOptionsUnlocked, state.partner.active) {
        settingsCategories(state.settings.developerOptionsUnlocked).filterNot {
            state.partner.active && it in gfnSupportCategories
        }
    }
    val reduceMotion = LocalReduceMotion.current
    val platformBringIntoViewSpec = LocalBringIntoViewSpec.current
    val density = LocalDensity.current
    val focusTopClearancePx = with(density) { SettingsFocusTopClearance.toPx() }
    val focusBottomClearancePx = with(density) { SettingsFocusBottomClearance.toPx() }
    val settingsBringIntoViewSpec = remember(
        tvProfile,
        platformBringIntoViewSpec,
        focusTopClearancePx,
        focusBottomClearancePx,
    ) {
        if (tvProfile) {
            platformBringIntoViewSpec
        } else {
            object : BringIntoViewSpec {
                override fun calculateScrollDistance(
                    offset: Float,
                    size: Float,
                    containerSize: Float,
                ): Float = settingsFocusScrollDistance(
                    itemOffsetPx = offset,
                    itemSizePx = size,
                    containerSizePx = containerSize,
                    topClearancePx = focusTopClearancePx,
                    bottomClearancePx = focusBottomClearancePx,
                )
            }
        }
    }
    val selectCategory = rememberSettingsSelection<SettingsCategory>(Triple(selectedCategory, showSearch, backRequestToken)) {
        onSearchQueryChange("")
        selectedCategory = it
    }
    LaunchedEffect(searchRequested, bottomSearch) {
        if (searchRequested && !bottomSearch) {
            delay(90)
            runCatching { searchFocusRequester.requestFocus() }
            keyboardController?.show()
        }
    }
    LaunchedEffect(categories) {
        if (selectedCategory != null &&
            (settingsCategoryParent(selectedCategory) ?: selectedCategory) !in categories
        ) {
            selectedCategory = null
        }
    }
    LaunchedEffect(state.settingsRouteTarget) {
        val routeTarget = state.settingsRouteTarget ?: return@LaunchedEffect
        val routeCategory = when (routeTarget) {
            SettingsRouteTarget.BugReports -> SettingsCategory.BugReports
            SettingsRouteTarget.Account -> SettingsCategory.Account
            SettingsRouteTarget.Updates -> SettingsCategory.Updates
            SettingsRouteTarget.Stream -> SettingsCategory.Stream
            SettingsRouteTarget.Interface -> SettingsCategory.Interface
        }
        if (selectedCategory != routeCategory || searchQuery.isNotBlank()) {
            onSearchQueryChange("")
            selectedCategory = routeCategory
        }
        viewModel.consumeSettingsRouteTarget(routeTarget)
    }
    BackHandler(enabled = selectedCategory != null && !(split && selectedCategory == SettingsCategory.Stream)) {
        selectedCategory = settingsCategoryParent(selectedCategory)
    }
    BackHandler(enabled = showSearch && !spacePresentation) { onSearchQueryChange("") }
    LaunchedEffect(searchQuery) {
        if (searchQuery.isNotBlank()) searchScroll.scrollTo(0)
    }
    LaunchedEffect(selectedCategory, split, showSearch) {
        onDetailRouteChange(showSearch || (selectedCategory != null &&
            (!split || settingsCategoryParent(selectedCategory) != null || selectedCategory == SettingsCategory.OnScreenControls)))
    }
    LaunchedEffect(selectedCategory, controllerNavigationEnabled) {
        val detailOpen = selectedCategory != null
        if (detailOpen && !tvProfile) {
            detailScroll.scrollTo(0)
        }
        if (detailOpen && controllerNavigationEnabled && !spacePresentation) {
            delay(90)
            runCatching { detailFocusRequester.requestFocus() }
        }
        if (tvProfile) {
            // Focus can scroll the first control into view while AnimatedContent is
            // still measuring the new route. Reset afterward so every TV detail
            // page opens with its header and remote Back hint fully visible.
            delay(30)
            scrollState.scrollTo(0)
        }
    }
    LaunchedEffect(backRequestToken) {
        if (backRequestToken > 0) {
            if (showSearch) onSearchQueryChange("") else selectedCategory = settingsCategoryParent(selectedCategory)
        }
    }
    DisposableEffect(Unit) {
        onDispose { onDetailRouteChange(false) }
    }
    CompositionLocalProvider(
        LocalSettingsControllerNavigationEnabled provides controllerNavigationEnabled,
        LocalBringIntoViewSpec provides settingsBringIntoViewSpec,
    ) {
        if (showSessionProxyWarning) {
            SessionProxyWarningDialog(
                onCancel = { showSessionProxyWarning = false },
                onEnable = {
                    viewModel.updateStreamSettings { s -> s.copy(sessionProxyEnabled = true) }
                    showSessionProxyWarning = false
                },
            )
        }
        val touchControls: @Composable () -> Unit = {
            OnScreenControlsSettings(
                touch = if (state.xboxActive) state.settings.androidTouch.copy(keyboardModeEnabled = false)
                    else state.settings.androidTouch,
                gamepadOnly = state.xboxActive,
                controlsVisible = if (state.xboxActive) state.settings.showXboxGamepad(tvProfile, controllerFamily != null)
                    else state.settings.androidTouch.enabled,
                onVisibilityChange = { visible ->
                    if (state.xboxActive) viewModel.setXboxTouchControls(visible)
                    else viewModel.updateTouchLayout(null, null) { it.copy(enabled = visible) }
                },
                stream = state.settings.stream,
                onTouchMouseSensitivityChange = { value ->
                    viewModel.updateStreamSettings { it.copy(touchMouseSensitivity = value) }
                },
                presets = state.settings.touchControlPresets,
                gyroscopeAvailable = remember { hasMobileGyroscope(touchSettingsContext) },
                onChange = { updated ->
                    viewModel.updateTouchLayout(null, null) { current ->
                        if (state.xboxActive) updated.withInputPreferencesFrom(current) else updated
                    }
                },
                onPresetsChange = viewModel::updateTouchPresets,
                onPresetImport = viewModel::importTouchControlPreset,
                onBack = { selectedCategory = null },
                modifier = Modifier.fillMaxSize(),
            )
        }
        if (spacePresentation && selectedCategory == SettingsCategory.OnScreenControls) {
            touchControls()
        } else if (spacePresentation) {
            SpaceSettingsLayout(
                state = state,
                viewModel = viewModel,
                selectedCategory = selectedCategory ?: SettingsCategory.General,
                categories = categories,
                detailFocusRequester = detailFocusRequester,
                onSelectCategory = selectCategory,
                showSessionProxyWarning = { showSessionProxyWarning = true },
            )
        } else {
            Row(Modifier.fillMaxSize()) {
                if (split) {
                    Box(Modifier.width(railWidth)) {
                        SettingsNavigation(
                            state, categories, selectCategory, onOpenSearch,
                            rail = true,
                            active = if (searchQuery.isBlank()) settingsCategoryParent(displayedCategory) ?: displayedCategory else null,
                        )
                    }
                    VerticalDivider(color = OpenNowPalette.PanelHairline)
                }
                Column(Modifier.weight(1f)) {
                    if (showSearch && !bottomSearch) {
                        NativeSearchField(
                            query = searchQuery,
                            onQueryChange = onSearchQueryChange,
                            placeholder = stringResource(R.string.search_settings),
                            focusRequester = searchFocusRequester,
                            gamepadImeMode = tvProfile,
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp),
                        )
                    }
                    SettingsControlStyle(compact, grouped = !tvProfile) {
                        if (displayedCategory == SettingsCategory.OnScreenControls && searchQuery.isBlank()) {
                            touchControls()
                        } else {
                            SettingsScrollPane(
                                scrollState, tvProfile, compact, split, state.settingsRefreshing, viewModel::refreshSettings,
                            ) {
                                SettingsRouteContent(
                                    targetState = displayedCategory,
                                    reduceMotion = reduceMotion,
                                    depth = ::settingsRouteDepth,
                                ) { category ->
                                    SettingsBody(
                                        state = state,
                                        viewModel = viewModel,
                                        tvProfile = tvProfile,
                                        controllerFamily = controllerFamily,
                                        searchQuery = searchQuery,
                                        selectedCategory = category,
                                        categories = categories,
                                        detailFocusRequester = detailFocusRequester,
                                        onSelectCategory = selectCategory,
                                        onBack = { selectedCategory = settingsCategoryParent(selectedCategory) },
                                        onOpenSearch = onOpenSearch,
                                        split = split,
                                        showSessionProxyWarning = { showSessionProxyWarning = true },
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SettingsScrollPane(
    scroll: ScrollState,
    tvProfile: Boolean,
    compact: Boolean,
    split: Boolean,
    refreshing: Boolean,
    onRefresh: () -> Unit,
    content: @Composable () -> Unit,
) {
    val focusManager = LocalFocusManager.current
    val gutter = when {
        compact -> 12.dp
        tvProfile || split -> 20.dp
        else -> 16.dp
    }
    SwipeToRefreshContainer(refreshing, onRefresh, Modifier.fillMaxSize(), enabled = !tvProfile) {
        Box(
            Modifier.fillMaxSize()
                .then(if (tvProfile) Modifier.onPreviewKeyEvent {
                    handleVerticalDpadFocusMove(it, focusManager)
                } else Modifier)
                .verticalScroll(scroll)
                .padding(start = gutter, end = gutter, top = if (compact) 8.dp else gutter, bottom = AppScrollEndSpacing),
        ) {
            content()
        }
    }
}

/** Keep 48 dp targets on short landscape screens, trimming only the space around controls. */
@Composable
private fun SettingsControlStyle(compact: Boolean, grouped: Boolean, content: @Composable () -> Unit) = ExpressiveSection {
    val rows = controlRowStyle()
    val sections = controlSectionStyle()
    CompositionLocalProvider(
        LocalControlRowStyle provides rows.copy(
            shape = RoundedCornerShape(22.dp),
            horizontalPadding = if (compact) 8.dp else rows.horizontalPadding,
            verticalPadding = if (compact) 3.dp else 7.dp,
            labelStyle = if (compact) MaterialTheme.typography.bodyMedium else MaterialTheme.typography.titleMedium,
            labelWeight = FontWeight.SemiBold,
            containerFocused = accentSurface(),
        ),
        LocalControlSectionStyle provides sections.copy(
            grouped = grouped,
            titleColor = MaterialTheme.colorScheme.primary,
            titleStyle = MaterialTheme.typography.titleMedium,
            itemSpacing = if (compact) 4.dp else 8.dp,
        ),
        content = content,
    )
}

/** Console settings keep the section rail visible beside the live controls. */
@Composable
private fun SpaceSettingsLayout(
    state: OpenNowUiState,
    viewModel: OpenNowViewModel,
    selectedCategory: SettingsCategory,
    categories: List<SettingsCategory>,
    detailFocusRequester: FocusRequester,
    onSelectCategory: (SettingsCategory) -> Unit,
    showSessionProxyWarning: () -> Unit,
) {
    val sections = categories.map { category ->
        SpaceSettingsSection(category.name, stringResource(category.titleRes), stringResource(category.summaryRes), category.icon)
    }
    SpaceSettingsFrame(sections, (settingsCategoryParent(selectedCategory) ?: selectedCategory).name,
        onSelect = { id -> onSelectCategory(SettingsCategory.valueOf(id)) }) {
        Column(Modifier.fillMaxWidth().focusRequester(detailFocusRequester).focusGroup(),
            verticalArrangement = Arrangement.spacedBy(14.dp)) {
            SettingsContent(state, viewModel, searchQuery = "", selectedCategory = selectedCategory,
                onSelectCategory = onSelectCategory, showSessionProxyWarning = showSessionProxyWarning)
        }
    }
}


@Composable
private fun SettingsBody(
    state: OpenNowUiState,
    viewModel: OpenNowViewModel,
    tvProfile: Boolean,
    controllerFamily: AndroidControllerFamily?,
    searchQuery: String,
    selectedCategory: SettingsCategory?,
    categories: List<SettingsCategory>,
    detailFocusRequester: FocusRequester,
    onSelectCategory: (SettingsCategory) -> Unit,
    onBack: () -> Unit,
    onOpenSearch: () -> Unit,
    split: Boolean,
    showSessionProxyWarning: () -> Unit,
) {
    when {
        searchQuery.isNotBlank() -> {
            SettingsContent(
                state = state,
                viewModel = viewModel,
                searchQuery = searchQuery,
                selectedCategory = null,
                onSelectCategory = onSelectCategory,
                showSessionProxyWarning = showSessionProxyWarning,
            )
        }
        selectedCategory == null -> {
            SettingsNavigation(
                state, categories, onSelectCategory, onOpenSearch,
                tvProfile = tvProfile,
            )
        }
        else -> {
            Column(
                Modifier.fillMaxWidth().then(if (split) Modifier.focusGroup() else Modifier.lockedFocusGroup()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                if (split && settingsCategoryParent(selectedCategory) == null) {
                    if (selectedCategory != SettingsCategory.BugReports) {
                        Text(
                            stringResource(selectedCategory.titleRes),
                            color = MaterialTheme.colorScheme.onSurface,
                            style = MaterialTheme.typography.headlineSmall,
                            fontWeight = FontWeight.Bold,
                            modifier = Modifier.padding(top = 4.dp),
                        )
                    }
                } else {
                    SettingsDetailHeader(
                        title = if (selectedCategory == SettingsCategory.BugReports) "" else stringResource(selectedCategory.titleRes),
                        summary = if (tvProfile && selectedCategory != SettingsCategory.BugReports) stringResource(selectedCategory.summaryRes) else null,
                        tvProfile = tvProfile,
                        controllerFamily = controllerFamily,
                        onBack = onBack,
                    )
                }
                Box(
                    Modifier
                        .fillMaxWidth()
                        .focusRequester(detailFocusRequester)
                        .focusGroup(),
                ) {
                    SettingsContent(
                        state = state,
                        viewModel = viewModel,
                        searchQuery = searchQuery,
                        selectedCategory = selectedCategory,
                        onSelectCategory = onSelectCategory,
                        showSessionProxyWarning = showSessionProxyWarning,
                    )
                }
            }
        }
    }
}

@Composable
private fun SettingsContent(
    state: OpenNowUiState,
    viewModel: OpenNowViewModel,
    searchQuery: String,
    selectedCategory: SettingsCategory?,
    onSelectCategory: (SettingsCategory) -> Unit,
    showSessionProxyWarning: () -> Unit,
) {
    if (selectedCategory in gfnSupportCategories && !state.partner.active) {
        if (selectedCategory == SettingsCategory.RequestGame) {
            RequestGamePanel()
        } else {
            key(state.authSession?.user?.userId, state.authSession?.provider ?: state.selectedProvider) {
                NetworkTestPanel(
                    stream = state.settings.stream,
                    onOpenStream = { onSelectCategory(SettingsCategory.Stream) },
                    test = viewModel::testNetwork,
                )
            }
        }
        return
    }
    val settings = state.settings
    val context = LocalContext.current
    val changelogs by produceState(emptyList<ChangelogEntry>(), context) {
        value = withContext(Dispatchers.IO) { ChangelogRepository(context).entries }
    }
    if (selectedCategory == SettingsCategory.Changelogs && searchQuery.isBlank()) {
        ChangelogSettingsContent(changelogs)
        return
    }
    val deviceHasBattery = rememberDeviceHasBattery()
    val fallbackMembershipTier = state.activeCloudAccount?.membershipTier
    val partnerActive = state.partner.active
    var pendingMicrophoneMode by remember { mutableStateOf<MicrophoneMode?>(null) }
    var showStreamMenuShortcutDialog by remember { mutableStateOf(false) }
    var showBugReportDialog by rememberSaveable { mutableStateOf(false) }
    val recordingFolderName by produceState<String?>(null, context, settings.recordingDirectoryUri) {
        value = settings.recordingDirectoryUri?.let { folder ->
            withContext(Dispatchers.IO) { StreamCaptureDestination.folderName(context, folder) }
        }
    }
    val recordingFolderLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocumentTree(),
    ) { uri ->
        if (uri != null) {
            if (StreamCaptureDestination.rememberFolder(context, uri)) {
                viewModel.setRecordingDirectory(uri.toString())
            } else {
                Toast.makeText(context, R.string.stream_record_folder_permission_failed, Toast.LENGTH_LONG).show()
            }
        }
    }
    val frontendGameFilesLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocumentTree(),
    ) { uri ->
        if (uri != null) {
            if (StreamCaptureDestination.rememberFolder(context, uri)) {
                viewModel.setFrontendGameFiles(uri.toString())
            } else {
                Toast.makeText(context, R.string.stream_record_folder_permission_failed, Toast.LENGTH_LONG).show()
            }
        }
    }
    val microphonePermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        val requestedMode = pendingMicrophoneMode
        pendingMicrophoneMode = null
        if (granted && requestedMode != null) {
            viewModel.updateSettings(
                settings.copy(
                    stream = settings.stream.copy(microphoneMode = requestedMode),
                ),
            )
        } else if (!granted) {
            Toast.makeText(
                context,
                context.getString(R.string.settings_microphone_permission_denied),
                Toast.LENGTH_LONG,
            ).show()
        }
    }
    if (showStreamMenuShortcutDialog) {
        AndroidStreamMenuShortcutDialog(
            currentShortcut = settings.streamMenuShortcut,
            onShortcutChange = { shortcut ->
                viewModel.updateSettings(settings.copy(streamMenuShortcut = shortcut))
                showStreamMenuShortcutDialog = false
            },
            onDismiss = { showStreamMenuShortcutDialog = false },
        )
    }
    if (showBugReportDialog) {
        CompletedSessionBugReportDialog(
            submission = state.bugReportSubmission,
            versionCheck = state.bugReportVersionCheck,
            update = state.androidUpdate,
            experimentalNvstEnabled = state.settings.stream.experimentalNvst,
            onSubmit = { title, description, knownIssueOverrideKey, details, files ->
                viewModel.submitBugReport(title, description, knownIssueOverrideKey, details, files)
            },
            onReset = viewModel::resetBugReportSubmission,
            onVersionCheck = viewModel::verifyBugReportVersion,
            onOpenUpdate = viewModel::performAndroidUpdatePrimaryAction,
            preflightProvider = {
                buildBugReportPreflightDeck(
                    BugReportPreflightEvidence(
                        requestedSettings = state.settings.stream,
                        recommendedSettings = state.recommendedStreamSettings,
                        nativeLowLatencyDecoderEnabled = state.settings.nativeLowLatencyDecoder,
                        runtimeDiagnostics = AndroidRuntimeDiagnostics.snapshot(context),
                        sessionReport = state.sessionReport,
                        codecReport = state.codecReport,
                        androidTvProfile = state.androidTvProfile,
                        serverZone = state.streamSession?.zone,
                        manuallySelectedServer = state.manuallySelectedServerForReport,
                        inputDiagnostics = NativeInputDiagnostics.snapshot(),
                    ),
                )
            },
            descriptionRes = R.string.bug_report_describe_english_from_settings,
            onDismiss = {
                if (!state.bugReportSubmission.uploading) {
                    val submitted = state.bugReportSubmission.submitted
                    showBugReportDialog = false
                    viewModel.resetBugReportSubmission()
                    if (submitted) viewModel.refreshBugReportThreads()
                }
            },
        )
    }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
    if (selectedCategory == SettingsCategory.Stream && settings.stream.shouldWarnAboutHighSettings()) {
        Surface(
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(12.dp),
            color = MaterialTheme.colorScheme.errorContainer,
        ) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(stringResource(R.string.settings_high_settings_warning_title), style = MaterialTheme.typography.titleSmall)
                Text(stringResource(R.string.settings_high_settings_warning_body), style = MaterialTheme.typography.bodyMedium)
            }
        }
    }
    val updates = SettingsCategory.Updates
    if (selectedCategory == SettingsCategory.General && searchQuery.isBlank()) {
        GeneralSettingsStyle { expressive ->
            SettingsDonationBanner(expressive = expressive)
            ControlNavigationRow(
                label = stringResource(updates.titleRes),
                leadingIcon = updates.icon,
                value = if (state.androidUpdate.visibleNoticeKey(state.dismissedAndroidUpdateNoticeKey) != null)
                    updateStatusTitle(state.androidUpdate) else null,
                onClick = { onSelectCategory(updates) },
            )
        }
    }
    CategorySettingsSection(selectedCategory, updates, searchQuery, stringResource(updates.titleRes),
        "update", "updates", "disable update checking", "checking", "check", "download", "install", "apk") {
        if (state.androidUpdate.apkUpdatesAllowed) {
            SettingSwitch(stringResource(R.string.settings_disable_update_checking), !settings.autoCheckForUpdates) { disabled ->
                viewModel.updateSettings(settings.copy(autoCheckForUpdates = !disabled))
            }
        }
        AndroidUpdatePanel(state = state, viewModel = viewModel)
    }
    val gameLanguageLabel = stringResource(R.string.settings_game_language)
    CategorySettingsSection(
        selectedCategory, SettingsCategory.General, searchQuery, stringResource(R.string.settings_section_language),
        "language", "locale", "english", "system default", "app language", "game language",
        "Portuguese", "Português", gameLanguageLabel, generalIcon = Icons.Rounded.Language,
    ) {
                val appLocale = currentAndroidAppLocale(context)
                val systemDefaultLabel = stringResource(R.string.app_language_system_default)
                val languageOptions = listOf(
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_SYSTEM, systemDefaultLabel),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_ENGLISH, stringResource(R.string.app_language_english)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_ARABIC, stringResource(R.string.app_language_arabic)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_GERMAN, stringResource(R.string.app_language_german)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_SPANISH, stringResource(R.string.app_language_spanish)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_FRENCH, stringResource(R.string.app_language_french)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_INDONESIAN, stringResource(R.string.app_language_indonesian)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_JAPANESE, stringResource(R.string.app_language_japanese)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_KOREAN, stringResource(R.string.app_language_korean)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_DUTCH, stringResource(R.string.app_language_dutch)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_POLISH, stringResource(R.string.app_language_polish)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_PORTUGUESE, stringResource(R.string.app_language_portuguese)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_ROMANIAN, stringResource(R.string.app_language_romanian)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_RUSSIAN, stringResource(R.string.app_language_russian)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_TURKISH, stringResource(R.string.app_language_turkish)),
                    ChoiceMenuOption(ANDROID_APP_LANGUAGE_SIMPLIFIED_CHINESE, stringResource(R.string.app_language_simplified_chinese)),
                )
                ChoiceMenuRow(
                    label = stringResource(R.string.settings_app_language),
                    options = languageOptions,
                    selectedLabel = if (appLocale.selectedLanguageTag.isBlank()) {
                        "$systemDefaultLabel (${appLocale.effectiveLanguageTag.ifBlank { "unknown" }})"
                    } else {
                        languageOptions.firstOrNull { it.value == appLocale.selectedLanguageTag }?.label
                            ?: appLocale.selectedLanguageTag
                    },
                ) { languageTag ->
                    setAndroidAppLanguage(context, languageTag)
                }
                if (!partnerActive) {
                    ChoiceOptionRow(
                        label = gameLanguageLabel,
                        options = gameLanguageOptions,
                        selectedValue = settings.stream.gameLanguage,
                        onSelect = viewModel::updateGameLanguage,
                    )
                }
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.Advanced, searchQuery, stringResource(R.string.settings_nerd_mode), "advanced", "advanced options", "nerd", "experimental", "diagnostics") {
                AdvancedOptionsSettings(settings = settings, viewModel = viewModel)
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.Stream, searchQuery, stringResource(R.string.settings_section_stream_quality), "stream", "quality", "preset", "data saver", "low", "medium", "high", "custom", "resolution", "aspect ratio", "fps", "bitrate") {
                ChoiceMenuRow(
                    label = stringResource(R.string.settings_stream_preset),
                    options = StreamPreset.entries.map { preset ->
                        ChoiceMenuOption(
                            value = preset.name,
                            label = streamPresetLabel(preset),
                        )
                    },
                    selectedLabel = streamPresetLabel(settings.streamPreset),
                ) { value ->
                    viewModel.applyStreamPreset(StreamPreset.valueOf(value))
                }
                state.recommendedStreamSettings?.let { recommended ->
                    SettingsSectionText(stringResource(R.string.settings_detected_recommendation, recommended.recommendationSummary()))
                }
                val recommendationOverrides = settings.stream.performanceOverridesComparedTo(
                    recommended = state.recommendedStreamSettings,
                    report = state.codecReport,
                )
                val performanceWarningReasons = settings.stream.lowPowerPerformanceWarningReasons(state.codecReport)
                val performanceWarnings = recommendationOverrides.ifEmpty { performanceWarningReasons }
                if (performanceWarnings.isNotEmpty()) {
                    DeviceStreamRecommendationWarning(
                        reasons = performanceWarnings,
                        recommended = state.recommendedStreamSettings,
                    )
                }
                val resolutionChoices = streamResolutionChoicesForAspect(settings.stream.aspectRatio).ifEmpty {
                    streamResolutionChoicesForAspect("16:9")
                }.filter { !partnerActive || it.value in (if (state.xboxActive) XBOX_RESOLUTIONS else BOOSTEROID_RESOLUTIONS) }
                val selectedResolution = if (partnerActive) settings.stream.resolution else normalizeStreamResolutionForAspectAndPlan(
                    settings.stream.resolution,
                    settings.stream.aspectRatio,
                    state.subscriptionInfo,
                    fallbackMembershipTier,
                )
                ChoiceMenuRow(
                    label = stringResource(R.string.settings_resolution),
                    options = resolutionChoices.map { choice ->
                        val available = partnerActive || choice.isAvailableFor(state.subscriptionInfo, fallbackMembershipTier)
                        ChoiceMenuOption(
                            value = choice.value,
                            label = choice.label,
                            enabled = available,
                            badge = if (available) null else choice.requiredPlanLabel,
                        )
                    },
                    selectedLabel = resolutionChoices.firstOrNull { it.value == selectedResolution }?.label ?: selectedResolution,
                ) {
                    viewModel.updateStreamSettings { s -> s.copy(resolution = it) }
                }
                if (!partnerActive) {
                    ChoiceMenuRow(
                        label = stringResource(R.string.settings_aspect_ratio),
                        options = streamAspectRatioOptions().map { aspectRatio ->
                            val choices = streamResolutionChoicesForAspect(aspectRatio)
                            val available = choices.any { it.isAvailableFor(state.subscriptionInfo, fallbackMembershipTier) }
                            ChoiceMenuOption(
                                value = aspectRatio,
                                label = aspectRatio,
                                enabled = available,
                                badge = if (available) null else choices.firstNotNullOfOrNull { it.requiredPlanLabel },
                            )
                        },
                        selectedLabel = settings.stream.aspectRatio,
                    ) {
                        viewModel.updateStreamSettings { s ->
                            s.copy(
                                aspectRatio = it,
                                resolution = normalizeStreamResolutionForAspectAndPlan(
                                    s.resolution,
                                    it,
                                    state.subscriptionInfo,
                                    fallbackMembershipTier,
                                ),
                            )
                        }
                    }
                }
                if (state.xboxActive) {
                    XboxScreenFitRow(settings.xboxScreenFit, viewModel::setXboxScreenFit)
                } else SettingSwitch(
                    label = stringResource(R.string.settings_stretch_stream_to_fit),
                    checked = settings.stretchStreamToFit,
                    onCheckedChange = viewModel::setStretchStreamToFit,
                )
                val maxFps = if (partnerActive) 120 else maxStreamFpsFor(state.subscriptionInfo, fallbackMembershipTier)
                val minFps = if (partnerActive) 60 else 30
                if (!state.xboxActive) NumberSlider(
                    label = stringResource(R.string.settings_fps),
                    value = settings.stream.fps.coerceAtMost(maxFps).toFloat(),
                    min = minFps.toFloat(),
                    max = maxFps.toFloat(),
                    step = minFps.toFloat(),
                    unit = "FPS",
                ) {
                    val fps = it.roundToInt().coerceIn(minFps, maxFps)
                    viewModel.updateStreamSettings { s -> s.copy(fps = fps) }
                }
                NumberSlider(
                    label = stringResource(R.string.settings_bitrate),
                    value = settings.stream.maxBitrateMbps.toFloat(),
                    min = 1f,
                    max = 150f,
                    step = 1f,
                    description = stringResource(R.string.settings_stream_bitrate_help),
                    descriptionProvider = { mbps -> streamBitrateUsageEstimate(mbps) },
                ) {
                    viewModel.updateStreamSettings { s -> s.copy(maxBitrateMbps = it.roundToInt()) }
                }
            }
    if (!partnerActive) {
        CategorySettingsSection(
            selectedCategory, SettingsCategory.Stream, searchQuery, stringResource(R.string.settings_dlss_overrides),
            "stream", "dlss", "nvidia", "dlaa", "super resolution", "upscaling", "frame generation", "ray reconstruction",
        ) {
            DlssOverrideSettings(
                overrides = settings.dlssOverrides,
                subscription = state.subscriptionInfo,
                fallbackMembershipTier = state.authSession?.user?.membershipTier,
                onChange = viewModel::updateDlssOverrides,
            )
        }
    }
    CategorySettingsSection(selectedCategory, SettingsCategory.Stream, searchQuery, stringResource(R.string.settings_section_stream_video), "stream", "video", "codec", "color", "hdr", "sharpening", "native streamer", "low latency", "native decoder", "decoder", "video output", "surface", "webrtc", "texture") {
                if (!partnerActive) {
                    val defaultOutput = defaultStreamVideoOutput(BuildConfig.PLAY_STORE_RELEASE, state.androidTvProfile)
                    val defaultVideoOutputLabel = stringResource(when (defaultOutput) {
                        StreamVideoOutput.MediaCodecSurface -> R.string.settings_video_output_default_surface
                        StreamVideoOutput.WebRtcTexture -> R.string.settings_video_output_default_texture
                        StreamVideoOutput.Default -> R.string.settings_video_output_default
                    })
                    val videoOutputOptions = listOf(
                        SettingsChoiceOption(StreamVideoOutput.Default.name, defaultVideoOutputLabel),
                        SettingsChoiceOption(StreamVideoOutput.MediaCodecSurface.name, stringResource(R.string.settings_video_output_surface)),
                        SettingsChoiceOption(StreamVideoOutput.WebRtcTexture.name, stringResource(R.string.settings_video_output_texture)),
                    )
                    ChoiceOptionRow(
                        stringResource(R.string.settings_video_output),
                        videoOutputOptions,
                        settings.stream.videoOutput.name,
                        description = stringResource(R.string.settings_video_output_desc),
                        selectedDisplayLabel = stringResource(when (settings.stream.videoOutput) {
                            StreamVideoOutput.Default -> R.string.settings_video_output_default
                            StreamVideoOutput.MediaCodecSurface -> R.string.settings_video_output_direct_short
                            StreamVideoOutput.WebRtcTexture -> R.string.settings_video_output_textures_short
                        }),
                    ) { output -> viewModel.updateVideoOutput(StreamVideoOutput.valueOf(output)) }
                }
                val comingSoonLabel = stringResource(R.string.option_coming_soon)
                val unavailableLabel = stringResource(R.string.common_unavailable)
                val h264H265OnlyLabel = stringResource(R.string.settings_av1_ten_bit_badge)
                val settingsAvailableStream = settings.stream.withAndroidSettingsAvailability()
                val codecChoices = androidCodecChoicePresentation(
                    stream = settings.stream,
                    codecReport = state.codecReport,
                    comingSoonLabel = comingSoonLabel,
                    unavailableLabel = unavailableLabel,
                )
                if (!state.xboxActive) ChoiceMenuRow(
                    label = stringResource(R.string.settings_codec),
                    options = codecChoices.options.filter {
                        !partnerActive || it.value in setOf(VideoCodec.H264.name, VideoCodec.AV1.name)
                    },
                    selectedLabel = codecChoices.selectedLabel,
                    description = stringResource(R.string.settings_stream_codec_help),
                ) { value ->
                    val selectedCodec = VideoCodec.valueOf(value)
                    val downgradedTenBit = selectedCodec == VideoCodec.AV1 &&
                        settings.stream.usesTenBitStreamProfile()
                    viewModel.updateStreamSettings { s ->
                        s.copy(codec = selectedCodec).withCodecColorCompatibility()
                    }
                    if (downgradedTenBit) {
                        Toast.makeText(
                            context,
                            context.getString(R.string.settings_av1_ten_bit_downgraded),
                            Toast.LENGTH_LONG,
                        ).show()
                    }
                }
                if (!partnerActive) {
                    val effectiveColorQuality = settingsAvailableStream.withCodecColorCompatibility().colorQuality
                    ChoiceMenuRow(
                        label = stringResource(R.string.settings_color),
                        options = ColorQuality.entries.map { quality ->
                            val available = quality.availableForCodec(settingsAvailableStream.codec)
                            ChoiceMenuOption(
                                value = quality.name,
                                label = quality.label,
                                enabled = available,
                                badge = when {
                                    available -> null
                                    settingsAvailableStream.codec == VideoCodec.AV1 && quality == ColorQuality.TenBit420 -> h264H265OnlyLabel
                                    else -> comingSoonLabel
                                },
                            )
                        },
                        selectedLabel = if (effectiveColorQuality == settings.stream.colorQuality) {
                            settings.stream.colorQuality.label
                        } else {
                            "${settings.stream.colorQuality.label} -> ${effectiveColorQuality.label}"
                        },
                        description = stringResource(R.string.settings_stream_color_help),
                    ) { value ->
                        viewModel.updateStreamSettings { s ->
                            val color = ColorQuality.valueOf(value)
                            s.copy(colorQuality = color, hdrEnabled = s.hdrEnabled && color.isTenBit())
                                .withCodecColorCompatibility()
                        }
                    }
                    if (settingsAvailableStream.codec == VideoCodec.AV1) {
                        SettingsSectionText(stringResource(R.string.settings_av1_ten_bit_hint))
                    }
                    HdrStreamSetting(
                        settings = settings,
                        planAllowed = settings.nerdMode && hasHdrStreamingPlan(state.subscriptionInfo, fallbackMembershipTier),
                        codecReport = state.codecReport,
                        onChange = viewModel::setHdrEnabled,
                    )
                    SettingSwitch(
                        label = stringResource(R.string.stream_panel_sharpening),
                        checked = settings.stream.streamSharpeningEnabled && !settingsAvailableStream.hdrEnabled,
                        enabled = !settingsAvailableStream.hdrEnabled,
                        description = stringResource(R.string.settings_stream_sharpening_desc),
                    ) {
                        viewModel.updateStreamSettings { s -> s.copy(streamSharpeningEnabled = it) }
                    }
                    if (settings.stream.streamSharpeningEnabled && !settingsAvailableStream.hdrEnabled) {
                        NumberSlider(
                            label = stringResource(R.string.stream_panel_sharpening_amount),
                            value = settings.stream.streamSharpeningAmount,
                            min = 0f,
                            max = 1f,
                            step = 0.05f,
                            description = stringResource(R.string.settings_stream_sharpening_amount_desc),
                        ) {
                            viewModel.updateStreamSettings { s -> s.copy(streamSharpeningAmount = it) }
                        }
                    }
                    SettingSwitch(
                        label = stringResource(R.string.settings_native_streamer),
                        checked = settings.nativeLowLatencyDecoder,
                        description = stringResource(R.string.settings_native_streamer_desc),
                    ) { enabled ->
                        viewModel.updateSettings(settings.copy(nativeLowLatencyDecoder = enabled))
                    }
                }
            }
    if (!partnerActive) {
        CategorySettingsSection(selectedCategory, SettingsCategory.Stream, searchQuery, stringResource(R.string.settings_section_stream_connection), "stream", "connection", "network", "region", "session proxy", "proxy") {
                    SettingSwitch(
                        label = stringResource(R.string.settings_browser_client_mode),
                        checked = settings.stream.browserClientMode,
                        description = stringResource(R.string.settings_browser_client_mode_desc),
                    ) { enabled ->
                        viewModel.updateStreamSettings { s -> s.copy(browserClientMode = enabled) }
                    }
                    if ((state.authSession?.provider ?: state.selectedProvider).supportsRegionSelection) {
                        ChoiceRow(stringResource(R.string.settings_region), listOf(stringResource(R.string.option_auto)) + state.regions.map { it.name }, state.regions.firstOrNull { it.url == settings.stream.region }?.name ?: stringResource(R.string.option_auto)) { label ->
                            val url = state.regions.firstOrNull { it.name == label }?.url.orEmpty()
                            viewModel.updateStreamSettings { s -> s.copy(region = url) }
                        }
                    }
                    SettingSwitch(stringResource(R.string.settings_session_proxy), settings.stream.sessionProxyEnabled) { enabled ->
                        if (enabled) {
                            showSessionProxyWarning()
                        } else {
                            viewModel.updateStreamSettings { s -> s.copy(sessionProxyEnabled = false) }
                        }
                    }
                    SettingsSectionText(stringResource(R.string.settings_session_proxy_hint))
                    if (settings.stream.sessionProxyEnabled) {
                        OutlinedTextField(
                            value = settings.stream.sessionProxyUrl,
                            onValueChange = { value -> viewModel.updateStreamSettings { s -> s.copy(sessionProxyUrl = value) } },
                            modifier = Modifier.fillMaxWidth(),
                            singleLine = true,
                            label = { Text(stringResource(R.string.settings_session_proxy_url)) },
                            placeholder = { Text("http://127.0.0.1:8080") },
                        )
                    }
                }
    }
    CategorySettingsSection(selectedCategory, SettingsCategory.Recording, searchQuery, stringResource(R.string.settings_section_recording_output), "recording", "recordings", "video", "mp4", "bitrate", "fps", "sharpness", "nitidez", "gravação", "upscale", "microphone", "camera", "narration") {
                ControlActionRow(
                    label = stringResource(R.string.settings_recording_folder),
                    actionLabel = stringResource(R.string.settings_recording_folder_choose),
                    value = recordingFolderName
                        ?: stringResource(if (settings.recordingDirectoryUri == null) {
                            R.string.settings_recording_folder_not_set
                        } else {
                            R.string.settings_recording_folder_selected
                        }),
                    onClick = { StreamCaptureDestination.launchFolderPicker(context, recordingFolderLauncher) },
                )
                SettingsSectionText(stringResource(R.string.settings_recording_next_session_hint))
                SettingSwitch(
                    label = stringResource(R.string.settings_recording_microphone),
                    checked = settings.stream.recordingMicrophoneEnabled,
                    description = stringResource(R.string.settings_recording_microphone_desc),
                ) { enabled -> viewModel.updateRecordingSettings { it.copy(recordingMicrophoneEnabled = enabled) } }
                SettingSwitch(
                    label = stringResource(R.string.settings_recording_camera),
                    checked = settings.stream.recordingCameraEnabled,
                    description = stringResource(R.string.settings_recording_camera_desc),
                ) { enabled -> viewModel.updateRecordingSettings { it.copy(recordingCameraEnabled = enabled) } }
                SettingSwitch(
                    label = stringResource(R.string.settings_recording_auto_bitrate),
                    checked = settings.stream.recordingBitrateMbps == 0,
                    description = stringResource(R.string.settings_recording_auto_bitrate_desc),
                ) { automatic ->
                    viewModel.updateRecordingSettings { stream ->
                        stream.copy(recordingBitrateMbps = if (automatic) 0 else stream.recordingBitrateMbps.takeIf { it in 2..50 } ?: 12)
                    }
                }
                if (settings.stream.recordingBitrateMbps > 0) {
                    NumberSlider(
                        label = stringResource(R.string.settings_recording_bitrate),
                        value = settings.stream.recordingBitrateMbps.coerceIn(2, 50).toFloat(),
                        min = 2f,
                        max = 50f,
                        step = 1f,
                        unit = stringResource(R.string.settings_recording_bitrate_unit),
                        description = stringResource(R.string.settings_recording_bitrate_desc),
                    ) { bitrate -> viewModel.updateRecordingSettings { it.copy(recordingBitrateMbps = bitrate.roundToInt()) } }
                }
                val recordingFpsOptions = listOf(
                    ChoiceMenuOption("0", stringResource(R.string.settings_recording_fps_auto)),
                    ChoiceMenuOption("24", stringResource(R.string.settings_recording_fps_24)),
                    ChoiceMenuOption("30", stringResource(R.string.settings_recording_fps_30)),
                    ChoiceMenuOption("60", stringResource(R.string.settings_recording_fps_60)),
                )
                ChoiceMenuRow(
                    label = stringResource(R.string.settings_recording_fps),
                    options = recordingFpsOptions,
                    selectedLabel = if (settings.stream.recordingFps == 0) stringResource(R.string.option_auto)
                        else "${settings.stream.recordingFps} FPS",
                    description = stringResource(R.string.settings_recording_fps_desc),
                ) { value -> viewModel.updateRecordingSettings { it.copy(recordingFps = value.toIntOrNull() ?: 0) } }
                SettingSwitch(
                    label = stringResource(R.string.settings_recording_sharpness),
                    checked = settings.stream.recordingSharpeningEnabled,
                    description = stringResource(R.string.settings_recording_sharpness_desc),
                ) { enabled -> viewModel.updateRecordingSettings { it.copy(recordingSharpeningEnabled = enabled) } }
                if (settings.stream.recordingSharpeningEnabled) {
                    NumberSlider(
                        label = stringResource(R.string.settings_recording_sharpness_amount),
                        value = settings.stream.recordingSharpeningAmount,
                        min = 0f,
                        max = 1f,
                        step = 0.05f,
                        description = stringResource(R.string.settings_recording_sharpness_amount_desc),
                    ) { amount -> viewModel.updateRecordingSettings { it.copy(recordingSharpeningAmount = amount) } }
                }
            }
        CategorySettingsSection(selectedCategory, SettingsCategory.Input, searchQuery, stringResource(R.string.settings_section_audio_keyboard), "input", "microphone", "mic", "voice", "audio", "keyboard", "shortcut", "layout", "language", "clipboard", "paste", "back", "esc", "escape") {
                SettingSwitch(
                    label = stringResource(R.string.settings_low_latency_game_audio),
                    checked = settings.lowLatencyGameAudio,
                    description = stringResource(R.string.settings_low_latency_game_audio_desc),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(lowLatencyGameAudio = enabled))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_microphone),
                    checked = settings.stream.microphoneMode != MicrophoneMode.Disabled,
                    description = stringResource(R.string.settings_microphone_desc),
                ) { enabled ->
                    if (!enabled) {
                        viewModel.updateSettings(
                            settings.copy(
                                stream = settings.stream.copy(microphoneMode = MicrophoneMode.Disabled),
                            ),
                        )
                    } else if (
                        ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) ==
                        PackageManager.PERMISSION_GRANTED
                    ) {
                        viewModel.updateSettings(
                            settings.copy(
                                stream = settings.stream.copy(microphoneMode = MicrophoneMode.VoiceActivity),
                            ),
                        )
                    } else {
                        pendingMicrophoneMode = MicrophoneMode.VoiceActivity
                        microphonePermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                    }
                }
                ChoiceOptionRow(stringResource(R.string.settings_keyboard_layout), keyboardLayoutOptions, settings.stream.keyboardLayout) {
                    viewModel.updateStreamSettings { s -> s.copy(keyboardLayout = it) }
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_back_as_escape),
                    checked = settings.androidBackAsEscape,
                    description = stringResource(R.string.settings_back_as_escape_description),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(androidBackAsEscape = enabled))
                }
                ControlActionRow(
                    label = stringResource(R.string.stream_menu_shortcut),
                    actionLabel = stringResource(R.string.stream_menu_shortcut_configure),
                    value = if (settings.streamMenuShortcut.equals(
                            DISABLED_ANDROID_STREAM_MENU_SHORTCUT,
                            ignoreCase = true,
                        )
                    ) {
                        stringResource(R.string.stream_menu_shortcut_disabled)
                    } else {
                        androidKeyboardShortcutDisplay(settings.streamMenuShortcut)
                    },
                    onClick = { showStreamMenuShortcutDialog = true },
                )
                SettingsSectionText(stringResource(R.string.stream_menu_shortcut_description))
                SettingSwitch(stringResource(R.string.settings_clipboard_paste), settings.clipboardPaste) { enabled -> viewModel.updateSettings(settings.copy(clipboardPaste = enabled)) }
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.Input, searchQuery, stringResource(R.string.settings_section_physical_input), "input", "physical", "bluetooth", "controller", "gamepad", "keyboard", "l3", "r3", "stick", "stream menu", "shortcut", "dead zone", "swap", "wasd", "arrows") {
                SettingsSectionText(stringResource(R.string.settings_physical_input_description))
                if (state.androidTvProfile) {
                    SettingSwitch(
                        label = stringResource(R.string.settings_tv_controller_mouse_auto_arm),
                        checked = settings.controllerMouseAutoArmOnTv,
                        description = stringResource(R.string.settings_tv_controller_mouse_auto_arm_description),
                    ) { enabled ->
                        viewModel.updateSettings(settings.copy(controllerMouseAutoArmOnTv = enabled))
                    }
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_stick_menu_shortcut),
                    checked = settings.stickMenuShortcut,
                    description = stringResource(R.string.settings_stick_menu_shortcut_description),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(stickMenuShortcut = enabled))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_multi_controller),
                    checked = settings.stream.multiControllerEnabled,
                    description = stringResource(R.string.settings_multi_controller_description),
                ) { enabled ->
                    viewModel.updateStreamSettings { stream -> stream.copy(multiControllerEnabled = enabled) }
                }
                NumberSlider(
                    label = stringResource(R.string.settings_physical_stick_dead_zone),
                    value = settings.physicalInput.stickDeadZone,
                    min = 0f,
                    max = 0.4f,
                    step = 0.01f,
                    valueFormatter = { "${(it * 100).roundToInt()}%" },
                ) { value ->
                    viewModel.updateSettings(settings.copy(physicalInput = settings.physicalInput.copy(stickDeadZone = value)))
                }
                NumberSlider(
                    label = stringResource(R.string.settings_physical_trigger_dead_zone),
                    value = settings.physicalInput.triggerDeadZone,
                    min = 0f,
                    max = 0.4f,
                    step = 0.01f,
                    valueFormatter = { "${(it * 100).roundToInt()}%" },
                ) { value ->
                    viewModel.updateSettings(settings.copy(physicalInput = settings.physicalInput.copy(triggerDeadZone = value)))
                }
                NumberSlider(
                    label = stringResource(R.string.settings_physical_stick_sensitivity),
                    value = settings.physicalInput.stickSensitivity,
                    min = 0.5f,
                    max = 2f,
                    step = 0.05f,
                    valueFormatter = { "%.2fx".format(it) },
                ) { value ->
                    viewModel.updateSettings(settings.copy(physicalInput = settings.physicalInput.copy(stickSensitivity = value)))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_physical_invert_stick_x),
                    checked = settings.physicalInput.invertStickX,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(physicalInput = settings.physicalInput.copy(invertStickX = enabled)))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_physical_invert_stick_y),
                    checked = settings.physicalInput.invertStickY,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(physicalInput = settings.physicalInput.copy(invertStickY = enabled)))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_physical_swap_ab),
                    checked = settings.physicalInput.swapAB,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(physicalInput = settings.physicalInput.copy(swapAB = enabled)))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_physical_swap_xy),
                    checked = settings.physicalInput.swapXY,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(physicalInput = settings.physicalInput.copy(swapXY = enabled)))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_physical_swap_movement_keys),
                    checked = settings.physicalInput.swapWASDAndArrows,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(physicalInput = settings.physicalInput.copy(swapWASDAndArrows = enabled)))
                }
                ControlActionRow(
                    label = stringResource(R.string.settings_physical_reset),
                    actionLabel = stringResource(R.string.action_reset),
                    onClick = { viewModel.updateSettings(settings.copy(physicalInput = PhysicalInputSettings())) },
                )
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.Input, searchQuery, stringResource(R.string.settings_section_pointer_input), "input", "pointer", "mouse", "lock", "grab", "capture", "fullscreen", "sensitivity", "acceleration", "scroll", "controller mouse", "mode", "select", "cursor", "joystick", "gamepad", "native touch", "tap", "stability", "finger", "direct click", "tap to click") {
                SettingSwitch(
                    label = stringResource(R.string.settings_mouse_lock),
                    checked = settings.externalMousePointerLock,
                    description = stringResource(R.string.settings_mouse_lock_desc),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(externalMousePointerLock = enabled))
                }
                NumberSlider("Mouse sensitivity", settings.stream.mouseSensitivity, 0.25f, 3f, 0.05f, valueFormatter = { "%.2fx".format(it) }) {
                    viewModel.updateStreamSettings { s -> s.copy(mouseSensitivity = it) }
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_physical_invert_mouse_x),
                    checked = settings.physicalInput.invertMouseX,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(physicalInput = settings.physicalInput.copy(invertMouseX = enabled)))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_physical_invert_mouse_y),
                    checked = settings.physicalInput.invertMouseY,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(physicalInput = settings.physicalInput.copy(invertMouseY = enabled)))
                }
                NumberSlider("Mouse acceleration", settings.stream.mouseAcceleration.toFloat(), 1f, 150f, 1f) {
                    viewModel.updateStreamSettings { s -> s.copy(mouseAcceleration = it.roundToInt()) }
                }
                val scrollHint = when {
                    settings.stream.mouseScrollSensitivity <= 20 -> "Very fast"
                    settings.stream.mouseScrollSensitivity <= 40 -> "Standard"
                    settings.stream.mouseScrollSensitivity <= 60 -> "Precise"
                    else -> "Slow"
                }
                NumberSlider(
                    label = "Mouse scroll sensitivity",
                    value = settings.stream.mouseScrollSensitivity.toFloat(),
                    min = 10f,
                    max = 100f,
                    step = 5f,
                    unit = " ($scrollHint)",
                ) { value ->
                    viewModel.updateStreamSettings { s -> s.copy(mouseScrollSensitivity = value.toInt()) }
                }
                SettingSwitch(
                    label = stringResource(R.string.stream_panel_mouse_mode),
                    checked = settings.controllerMouseEmulation,
                    description = "Toggle in Stream Controls per session. Left stick moves the cursor, right stick scrolls, A button clicks, B button right-clicks.",
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(controllerMouseEmulation = enabled))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_hold_select_mouse),
                    checked = settings.holdSelectForMouseMode,
                    description = stringResource(R.string.settings_hold_select_mouse_description),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(holdSelectForMouseMode = enabled))
                }
                if (!state.androidTvProfile) {
                    // Sends fingers to the PC as a real touchscreen, so games with a touch mode switch
                    // to it themselves. Auto is limited to catalog variants that advertise touch.
                    val effectiveNativeTouchMode = settings.androidTouch.effectiveNativeTouchMode()
                    ChoiceMenuRow(
                        label = "Native touch",
                        options = NativeTouchMode.entries.map { mode ->
                            ChoiceMenuOption(value = mode.name, label = nativeTouchModeLabel(mode))
                        },
                        selectedLabel = nativeTouchModeLabel(effectiveNativeTouchMode),
                        description = stringResource(R.string.settings_native_touch_mode_desc),
                    ) { value ->
                        val mode = NativeTouchMode.entries.firstOrNull { it.name == value } ?: NativeTouchMode.Off
                        viewModel.updateSettings(
                            settings.copy(androidTouch = settings.androidTouch.withNativeTouchMode(mode)),
                        )
                    }
                    if (
                        effectiveNativeTouchMode == NativeTouchMode.Auto &&
                        settings.stream.requiresNativeDesktopCloudMatchMode()
                    ) {
                        SettingsSectionText(stringResource(R.string.settings_native_touch_high_performance_hint))
                    }
                }
                SettingSwitch(stringResource(R.string.stream_panel_finger_mouse), settings.androidTouch.mousePad) { enabled -> viewModel.updateSettings(settings.copy(androidTouch = settings.androidTouch.copy(mousePad = enabled))) }
                TouchMouseButtonDragSwitch(
                    settings.androidTouch.mouseButtonDragEnabled,
                    onDragEnabledChange = viewModel::setMouseButtonDragEnabled,
                )
                if (settings.androidTouch.mousePad) {
                    TouchMouseSensitivitySlider(settings.stream) { value ->
                        viewModel.updateStreamSettings { it.copy(touchMouseSensitivity = value) }
                    }
                    Column(Modifier.padding(start = 24.dp)) {
                        SettingSwitch(stringResource(R.string.stream_mouse_with_touch_controller), settings.androidTouch.mouseWithTouchController) { enabled ->
                            viewModel.updateSettings(settings.copy(androidTouch = settings.androidTouch.copy(mouseWithTouchController = enabled)))
                        }
                        SettingsSectionText(stringResource(R.string.stream_mouse_with_touch_controller_description))
                    }
                    Column(Modifier.padding(start = 24.dp)) {
                        SettingSwitch(
                            label = stringResource(R.string.stream_tap_to_click),
                            checked = settings.androidTouch.mouseTapToClick,
                            description = stringResource(R.string.stream_tap_to_click_description),
                        ) { enabled ->
                            viewModel.updateSettings(settings.copy(androidTouch = settings.androidTouch.copy(mouseTapToClick = enabled)))
                        }
                        SettingSwitch(stringResource(R.string.stream_panel_direct_click), settings.androidTouch.mouseDirectClick) { enabled -> viewModel.updateSettings(settings.copy(androidTouch = settings.androidTouch.copy(mouseDirectClick = enabled))) }
                    }
                }
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.Input, searchQuery, stringResource(R.string.settings_section_controller_touch), "input", "rumble", "touch", "keyboard", "mouse", "wasd", "on-screen", "controller", "style", "skin", "theme", "colour", "color", "labels", "layout", "scale", "size", "opacity", "edge", "padding", "offset", "horizontal", "vertical", "controls", "visible", "hide", "programmable", "extra", "accessibility", "guide", "home", "stick", "joystick", "analog", "dynamic", "dead zone", "button") {
                ControlNavigationRow(
                    label = stringResource(R.string.controls_title),
                    value = stringResource(R.string.controls_summary),
                    onClick = { onSelectCategory(SettingsCategory.OnScreenControls) },
                )
                if (settings.androidPhysicalControllerPromptDismissed) {
                    ControlActionRow(
                        label = stringResource(R.string.settings_show_controller_prompt_again),
                        actionLabel = stringResource(R.string.action_reset),
                        value = stringResource(R.string.settings_show_controller_prompt_again_desc),
                        onClick = { viewModel.updateSettings(settings.resettingControllerPrompt()) },
                    )
                }
                SettingSwitch(
                    label = stringResource(R.string.stream_panel_vibration),
                    checked = settings.vibrationEnabled,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(vibrationEnabled = enabled))
                }
                if (settings.vibrationEnabled) {
                    val hapticsOutputOptions = listOf(
                        SettingsChoiceOption(
                            HapticsOutputPreference.Auto.name,
                            stringResource(R.string.settings_haptics_output_auto),
                        ),
                        SettingsChoiceOption(
                            HapticsOutputPreference.Controller.name,
                            stringResource(R.string.settings_haptics_output_controller),
                        ),
                        SettingsChoiceOption(
                            HapticsOutputPreference.Device.name,
                            stringResource(R.string.settings_haptics_output_device),
                        ),
                    )
                    ChoiceOptionRow(
                        stringResource(R.string.settings_haptics_output),
                        hapticsOutputOptions,
                        settings.hapticsOutput.name,
                        description = stringResource(R.string.settings_haptics_output_desc),
                    ) { name ->
                        viewModel.updateSettings(
                            settings.copy(hapticsOutput = HapticsOutputPreference.valueOf(name)),
                        )
                    }
                }
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.Interface, searchQuery, stringResource(R.string.settings_section_appearance), "interface", "ui", "appearance", "space", "experimental", "console", "controller", "force landscape", "orientation", "rotation", "dynamic color", "system colors", "accent", "interface style", "material 3", "liquid glass", "expressive", "border", "effects", "bonanza", "cinema", "catalog", "background", "navigation", "sidebar", "opacity", "transparency", "wallpaper", "image", "custom", "tv", "safe area", "screen padding", "overscan", "useless mascot", "screensaver", "inactivity") {
                SpaceUiSettingsToggle(
                    checked = settings.experimentalSpaceUi,
                    onCheckedChange = viewModel::setSpaceUiEnabled,
                )
                SettingSwitch(
                    label = stringResource(R.string.settings_force_landscape),
                    description = stringResource(R.string.settings_force_landscape_desc),
                    checked = settings.forceLandscape,
                ) { viewModel.updateSettings(settings.copy(forceLandscape = it)) }
                if (!state.canCustomizeAppearance && state.adPolicy?.personalization == true) {
                    AppearanceUnlockOffer(
                        onEarned = viewModel::unlockAppearanceCustomization,
                        isCurrentDestination = { viewModel.screenState.value.page == AppPage.Settings },
                    )
                }
                InterfaceStylePicker(settings, state.canCustomizeAppearance, viewModel::updateSettings)
                val accentOptions = selectableUiAccents().map { it to uiAccentLabel(it) }
                SettingSwitch(
                    label = stringResource(R.string.settings_dynamic_color),
                    checked = settings.dynamicColor,
                    enabled = state.canCustomizeAppearance,
                ) { viewModel.updateSettings(settings.copy(dynamicColor = it)) }
                SettingSwitch(
                    label = stringResource(R.string.settings_custom_navigation_background),
                    checked = settings.navigationRailBackgroundOpacity != null,
                    enabled = state.canCustomizeAppearance,
                    description = stringResource(R.string.settings_custom_navigation_background_desc),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(navigationRailBackgroundOpacity = if (enabled) 0.75f else null))
                }
                settings.navigationRailBackgroundOpacity?.let { opacity ->
                    NumberSlider(
                        label = stringResource(R.string.settings_navigation_background_opacity),
                        value = opacity,
                        min = 0f,
                        max = 1f,
                        step = 0.01f,
                        enabled = state.canCustomizeAppearance,
                    ) { value -> viewModel.updateSettings(settings.copy(navigationRailBackgroundOpacity = value)) }
                }
                ChoiceRow(
                    label = stringResource(R.string.settings_accent),
                    enabled = state.canCustomizeAppearance,
                    options = accentOptions.map { it.second },
                    selected = accentOptions.firstOrNull { it.first == settings.uiAccent }?.second ?: accentOptions.first().second,
                    activeOutlineColor = LocalActiveSelectionColor.current.takeIf { LocalActiveSelectionEnabled.current },
                    activeOutlineSecondaryColor = LocalActiveSelectionSecondaryColor.current.takeIf { LocalActiveSelectionEnabled.current },
                ) { label ->
                    accentOptions.firstOrNull { it.second == label }?.first?.let { accent ->
                        viewModel.updateSettings(settings.copy(uiAccent = accent))
                    }
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_static_outlines),
                    checked = settings.liveSelectedOutlines,
                    description = stringResource(R.string.settings_static_outlines_desc),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(liveSelectedOutlines = enabled))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_absolute_cinema_effects),
                    checked = settings.absoluteCinemaEffects,
                    description = stringResource(R.string.settings_absolute_cinema_effects_desc),
                ) { enabled ->
                    viewModel.updateSettings(
                        settings.copy(
                            absoluteCinemaEffects = enabled,
                            absoluteCinemaEverywhere = settings.absoluteCinemaEverywhere && enabled,
                        ),
                    )
                }
                SelectionEffectColorSetting(settings, enabled = state.canCustomizeAppearance) { colors ->
                    viewModel.updateSettings(settings.copy(selectionEffectColors = colors))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_im_crazy),
                    checked = settings.absoluteCinemaEverywhere,
                    enabled = settings.absoluteCinemaEffects,
                    description = stringResource(R.string.settings_im_crazy_desc),
                    indentLevel = 1,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(absoluteCinemaEverywhere = enabled))
                }
                SettingSwitch(
                    label = stringResource(R.string.screensaver_name),
                    checked = settings.uselessMascotEnabled,
                    description = stringResource(R.string.screensaver_description),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(uselessMascotEnabled = enabled))
                }
                if (settings.uselessMascotEnabled) {
                    NumberSlider(
                        label = stringResource(R.string.settings_useless_mascot_delay),
                        value = settings.uselessMascotDelaySeconds.toFloat(),
                        min = 5f,
                        max = 300f,
                        step = 5f,
                        unit = "s",
                    ) { seconds ->
                        viewModel.updateSettings(settings.copy(uselessMascotDelaySeconds = seconds.toInt()))
                    }
                }
                if (BuildConfig.LOCAL_APP_LAUNCHER_SUPPORTED) {
                    SettingSwitch(
                        label = stringResource(R.string.settings_local_apps),
                        checked = settings.localAppsEnabled,
                        description = stringResource(R.string.settings_local_apps_desc),
                    ) { enabled ->
                        viewModel.updateSettings(settings.copy(localAppsEnabled = enabled))
                    }
                    if (settings.localAppsEnabled) {
                        DefaultLauncherSetting()
                    }
                }
                NumberSlider(stringResource(R.string.settings_tv_safe_area), settings.tvSafeAreaPaddingDp, 0f, 72f, 2f, unit = "dp") { value ->
                    viewModel.updateSettings(settings.copy(tvSafeAreaPaddingDp = value))
                }
                CatalogBackgroundSettings(
                    settings = settings,
                    viewModel = viewModel,
                    enabled = state.canCustomizeAppearance,
                )
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.Interface, searchQuery, stringResource(R.string.settings_section_library_navigation), "interface", "launch page", "default page", "store", "library", "compact", "cards", "titles", "favorites", "favourites", "save", "icon", "premium", "marker", "game card size", "server selector", "hero", "banner", "featured", "landscape", "new games") {
                SettingSwitch(
                    label = stringResource(R.string.settings_landscape_new_games),
                    checked = settings.landscapeNewGamesHero,
                    description = stringResource(R.string.settings_landscape_new_games_desc),
                ) { enabled ->
                    viewModel.updateSettings(
                        settings.copy(
                            landscapeNewGamesHero = enabled,
                            landscapeNewGamesHeroCollapsed = if (enabled) false else settings.landscapeNewGamesHeroCollapsed,
                        ),
                    )
                }
                val launchPageOptions = AppLaunchPage.entries.map { page -> page to appLaunchPageLabel(page) }
                ChoiceRow(
                    stringResource(R.string.settings_launch_page),
                    launchPageOptions.map { it.second },
                    launchPageOptions.firstOrNull { it.first == settings.launchPage }?.second
                        ?: launchPageOptions.first().second,
                ) { label ->
                    launchPageOptions.firstOrNull { it.second == label }?.first?.let { page ->
                        viewModel.updateSettings(settings.copy(launchPage = page))
                    }
                }
                SettingSwitch(stringResource(R.string.settings_compact_cards), settings.compactGameCards) { viewModel.updateSettings(settings.copy(compactGameCards = it)) }
                SettingSwitch(stringResource(R.string.settings_show_card_titles), settings.showCardTitles) { viewModel.updateSettings(settings.copy(showCardTitles = it)) }
                SettingSwitch(
                    label = stringResource(R.string.settings_show_favorite_icon),
                    checked = settings.showFavoriteIconOnGameCards,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(showFavoriteIconOnGameCards = enabled))
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_show_premium_marker),
                    checked = settings.showPremiumMarker,
                    description = stringResource(R.string.settings_show_premium_marker_desc),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(showPremiumMarker = enabled))
                }
                NumberSlider(
                    label = stringResource(R.string.settings_card_size),
                    value = settings.posterSizeScale,
                    min = MIN_GAME_CARD_SCALE,
                    max = MAX_GAME_CARD_SCALE,
                    step = 0.05f,
                    description = stringResource(R.string.settings_card_size_desc),
                ) { value ->
                    viewModel.updateSettings(settings.copy(posterSizeScale = value))
                }
                SettingSwitch(stringResource(R.string.settings_hide_server_selector), settings.hideServerSelector) { viewModel.updateSettings(settings.copy(hideServerSelector = it)) }
                SettingSwitch(
                    label = stringResource(R.string.settings_frontend_game_files),
                    checked = settings.frontendGameFilesUri != null,
                    description = stringResource(R.string.settings_frontend_game_files_desc),
                ) { enabled ->
                    if (enabled) StreamCaptureDestination.launchFolderPicker(context, frontendGameFilesLauncher)
                    else viewModel.setFrontendGameFiles(null)
                }
                if (settings.frontendGameFilesUri != null) {
                    SettingSwitch(
                        label = stringResource(R.string.settings_frontend_game_files_favorites),
                        checked = settings.frontendGameFilesOnlyFavorites,
                        description = stringResource(R.string.settings_frontend_game_files_favorites_desc),
                    ) { viewModel.updateSettings(settings.copy(frontendGameFilesOnlyFavorites = it)) }
                }
            }
    if (selectedCategory == SettingsCategory.Interface && searchQuery.isBlank()) ControlSection("") {
        ControlNavigationRow(
            label = stringResource(R.string.overlay_title),
            leadingIcon = SettingsCategory.Overlay.icon,
            onClick = { onSelectCategory(SettingsCategory.Overlay) },
        )
    }
    if (selectedCategory == SettingsCategory.Overlay || searchQuery.isNotBlank()) {
        OverlaySettings(settings, searchQuery, viewModel::updateSettings)
    }
    CategorySettingsSection(selectedCategory, SettingsCategory.Interface, searchQuery, stringResource(R.string.settings_section_sounds_sessions), "interface", "controller", "sounds", "button", "tone", "session counter", "session report", "quality summary", "intro", "music", "queue") {
                SettingSwitch(
                    label = stringResource(R.string.settings_button_press_tones),
                    checked = settings.controllerUiSounds,
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(controllerUiSounds = enabled))
                }
                SettingSwitch(stringResource(R.string.settings_session_counter), settings.sessionCounterEnabled) { viewModel.updateSettings(settings.copy(sessionCounterEnabled = it)) }
                SettingSwitch(
                    label = stringResource(R.string.settings_show_session_report),
                    checked = settings.showSessionReportAfterStream,
                    description = stringResource(R.string.settings_show_session_report_desc),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(showSessionReportAfterStream = enabled))
                }
                SettingSwitch(stringResource(R.string.settings_stream_intro_music), settings.streamIntroMusic) { enabled ->
                    viewModel.updateSettings(settings.copy(streamIntroMusic = enabled))
                }
                if (settings.streamIntroMusic) {
                    val introStartOptions = IntroMusicStartMode.entries.map { mode ->
                        mode to introMusicStartModeLabel(mode)
                    }
                    ChoiceRow(
                        stringResource(R.string.settings_stream_intro_music_start),
                        introStartOptions.map { it.second },
                        introStartOptions.firstOrNull { it.first == settings.streamIntroStartMode }?.second
                            ?: introStartOptions.first().second,
                    ) { label ->
                        introStartOptions.firstOrNull { it.second == label }?.first?.let { mode ->
                            viewModel.updateSettings(settings.copy(streamIntroStartMode = mode))
                        }
                    }
                }
                SettingSwitch(stringResource(R.string.settings_queue_ready_music), settings.queueReadyMusic) { enabled ->
                    viewModel.updateSettings(settings.copy(queueReadyMusic = enabled))
                }
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.General, searchQuery, stringResource(R.string.settings_section_setup), "setup", "intro", "onboarding", "welcome", "first run", "walkthrough", "tour", "getting started", generalIcon = Icons.Rounded.Tune) {
                ControlActionRow(
                    label = stringResource(R.string.settings_run_setup_again),
                    actionLabel = stringResource(R.string.action_open),
                    value = stringResource(R.string.settings_run_setup_again_desc),
                    onClick = { viewModel.updateSettings(settings.restartingSetupFlow()) },
                )
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.General, searchQuery, "App Data", "app data", "data", "cache", "clear", "reset", "settings", "backup", "restore", "controller layout", "tutorial", "guide", "wipe", "relaunch", "fresh install", generalIcon = Icons.Rounded.Storage) {
                AppDataSettingsPanel(viewModel = viewModel)
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.Account, searchQuery, stringResource(R.string.settings_category_account), "account", "login", "logout", "sign in", "saved", "provider", "membership", "subscription", "tv", "pair", "phone", "qr") {
                AccountSettingsPanel(
                    state = state,
                    viewModel = viewModel,
                    onOpenTvPairing = { onSelectCategory(SettingsCategory.TvPairing) },
                    searchMode = searchQuery.isNotBlank(),
                )
            }
    if (searchQuery.isNotBlank() && !partnerActive) {
        for (category in gfnSupportCategories) {
            val title = stringResource(category.titleRes)
            val keywords = if (category == SettingsCategory.TestNetwork) "ping latency wifi region" else "games catalog NVIDIA"
            SearchableSettingsSection(searchQuery, "", title, stringResource(category.summaryRes), "support", keywords) {
                ControlNavigationRow(title, onClick = { onSelectCategory(category) }, leadingIcon = category.icon)
            }
        }
    }
    CategorySettingsSection(selectedCategory, SettingsCategory.BugReports, searchQuery, if (selectedCategory == SettingsCategory.BugReports && searchQuery.isBlank()) "" else stringResource(R.string.settings_category_bug_reports), "bug", "report", "issue", "status", "reply", "comment", "support", "published", "vote", "logs") {
                BugReportsSettings(
                    publishedState = state.publishedBugs,
                    requestedReportId = state.bugReportThreads.requestedReportId,
                    onRefreshPublished = { viewModel.refreshPublishedBugs() },
                    onLoadMore = { viewModel.refreshPublishedBugs(loadMore = true) },
                    onVote = viewModel::votePublishedBug,
                    onUploadLogs = viewModel::uploadPublishedBugLogs,
                ) {
                    BugReportThreadsSettings(
                        state = state.bugReportThreads,
                        onReplyOpened = viewModel::consumeBugReportReply,
                        onRefresh = viewModel::refreshBugReportThreads,
                        onNewReport = {
                            viewModel.resetBugReportSubmission()
                            showBugReportDialog = true
                        },
                        onComment = viewModel::commentOnBugReport,
                        onClose = viewModel::closeBugReport,
                        onDelete = viewModel::deleteBugReport,
                    )
                }
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.TvPairing, searchQuery, stringResource(R.string.tv_pair_settings_title), "tv", "pair", "phone", "qr", "code", "network") {
                LocalTvSettingsPanel(
                    state = state,
                    viewModel = viewModel,
                    showTitle = false,
                )
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.Advanced, searchQuery, stringResource(R.string.settings_experimental_streaming), "experimental", "stream", "network", "dynamic", "adjustment", "nvst", "l4s", "session", "launch", "failure", "battery", "optimization", "background", "allow", "run", "slide", "direct click", "double tap", "finger", "mouse", "touch") {
                SettingSwitch(
                    label = stringResource(R.string.stream_slide_direct_click_experimental),
                    checked = settings.androidTouch.experimentalSlideDirectClick,
                    description = stringResource(R.string.stream_slide_direct_click_description),
                ) { enabled ->
                    viewModel.updateSettings(settings.copy(androidTouch = settings.androidTouch.copy(experimentalSlideDirectClick = enabled)))
                }
                SettingSwitch(
                    label = "NVST Transport",
                    checked = settings.stream.experimentalNvst,
                    description = "Try native NVST streaming for new sessions. Off by default while compatibility and stability issues are investigated.",
                ) {
                    viewModel.updateStreamSettings { s -> s.copy(experimentalNvst = it) }
                }
                ChoiceMenuRow(
                    label = stringResource(R.string.settings_dynamic_network_adjustment),
                    options = listOf(
                        ChoiceMenuOption("fixed", stringResource(R.string.settings_network_adjustment_fixed)),
                        ChoiceMenuOption("custom", stringResource(R.string.settings_network_adjustment_custom)),
                    ),
                    selectedLabel = stringResource(
                        if (settings.stream.experimentalDynamicNetworkAdjustment) R.string.settings_network_adjustment_custom
                        else R.string.settings_network_adjustment_fixed,
                    ),
                    description = stringResource(R.string.settings_dynamic_network_adjustment_desc),
                ) { choice ->
                    viewModel.updateDynamicNetworkAdjustment(choice == "custom")
                }
                if (settings.stream.experimentalDynamicNetworkAdjustment && settings.stream.maxBitrateMbps > 1) {
                    NumberSlider(
                        label = stringResource(R.string.settings_dynamic_minimum_bitrate),
                        value = settings.stream.experimentalDynamicMinimumBitrateMbps.coerceIn(1, settings.stream.maxBitrateMbps).toFloat(),
                        min = 1f,
                        max = settings.stream.maxBitrateMbps.toFloat(),
                        step = 1f,
                        unit = "Mbps",
                        description = stringResource(R.string.settings_dynamic_minimum_bitrate_desc),
                    ) { mbps ->
                        viewModel.updateDynamicMinimumBitrate(mbps.roundToInt())
                    }
                }
                SettingSwitch(
                    label = stringResource(R.string.settings_l4s),
                    checked = settings.stream.enableL4S,
                    description = stringResource(R.string.settings_l4s_desc),
                ) {
                    viewModel.updateStreamSettings { s -> s.copy(enableL4S = it) }
                }
                if (deviceHasBattery) {
                    SettingsSectionText(stringResource(R.string.settings_battery_optimization_title), heading = true)
                    BatteryOptimizationPanel()
                }
            }
    CategorySettingsSection(selectedCategory, SettingsCategory.Advanced, searchQuery, "Codec Diagnostics", "codec", "diagnostics", "probe", "av1", "h264", "h265", "hevc", "decode") {
                    CodecDiagnosticsPanel(state.codecReport)
                }
    CategorySettingsSection(selectedCategory, SettingsCategory.Advanced, searchQuery, "Debug Logs", "debug", "logs", "logcat", "events", "export", "json", "cloudmatch", "queue", "stream") {
                    DebugLogsPanel(state = state, viewModel = viewModel)
                }
    CategorySettingsSection(selectedCategory, SettingsCategory.About, searchQuery, stringResource(R.string.settings_category_about), "about", "version", "build", "app", "github", "developer", "kiefer", "zortos", "opennow", "repository") {
                AppVersionPanel(settings = settings, onSettingsChange = viewModel::updateSettings)
                OpenNowGitHubPanel()
                DeveloperPanel()
            }
    CategorySettingsSection(
        selectedCategory, SettingsCategory.About, searchQuery, stringResource(R.string.settings_section_notices),
        stringResource(R.string.settings_notice_ads), stringResource(R.string.ad_support_id), "advertising",
    ) {
        var showAdsNotice by remember { mutableStateOf(false) }
        ControlNavigationRow(
            label = stringResource(R.string.settings_notice_ads),
            onClick = { showAdsNotice = true },
        )
        state.adSupportId?.let { id ->
            val clipboard = LocalClipboard.current
            val scope = rememberCoroutineScope()
            ControlActionRow(
                label = stringResource(R.string.ad_support_id),
                value = id,
                actionLabel = stringResource(R.string.ad_support_copy),
                onClick = {
                    scope.launch {
                        clipboard.copyPlainText(id)
                        Toast.makeText(context, R.string.ad_support_copied, Toast.LENGTH_SHORT).show()
                    }
                },
            )
        }
        if (showAdsNotice) {
            SupportNoticeDialog(onDismiss = { showAdsNotice = false })
        }
    }
    if (searchQuery.isNotBlank()) {
        CategorySettingsSection(selectedCategory, SettingsCategory.Changelogs, searchQuery, stringResource(R.string.changelog_title), "changelog", "release", "notes", "what's new", "update") {
                ControlActionRow(
                    label = stringResource(R.string.changelog_history),
                    actionLabel = stringResource(R.string.changelog_open),
                    value = changelogs.firstOrNull()?.let { "${it.version} · ${it.versionCode}" },
                    onClick = { onSelectCategory(SettingsCategory.Changelogs) },
                )
        }
    }
    CategorySettingsSection(selectedCategory, SettingsCategory.About, searchQuery, stringResource(R.string.settings_section_thanks), "thanks", "credits", "contributors", "darkevilpt", "discord", "community", "support", "donate", "donation", "paypal", "printedwaste") {
                ThanksPanel()
            }
    if (settings.developerOptionsUnlocked) {
        CategorySettingsSection(selectedCategory, SettingsCategory.Developer, searchQuery, stringResource(R.string.settings_category_developer), "developer", "developer options", "demo", "mask", "screenshots", "debug", "reset", "wipe", "diagnostics", "runtime", "environment", "flows", "onboarding", "cache", "clear ad state", "reward") {
                    DeveloperOptionsPanel(state = state, viewModel = viewModel)
                }
    }
    }
}

@Composable
private fun DeviceStreamRecommendationWarning(
    reasons: List<String>,
    recommended: StreamSettings?,
) {
    val warningColor = Color(0xffffc266)
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        color = warningColor.copy(alpha = 0.10f),
        contentColor = SettingsText,
        border = BorderStroke(1.dp, warningColor.copy(alpha = 0.38f)),
    ) {
        Column(
            modifier = Modifier.padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                stringResource(R.string.settings_above_recommendation),
                color = warningColor,
                fontWeight = FontWeight.Bold,
                style = MaterialTheme.typography.labelLarge,
            )
            Text(
                reasons.joinToString(", "),
                color = SettingsText,
                style = MaterialTheme.typography.bodyMedium,
            )
            Text(
                recommended?.let {
                    "Use Recommended (${it.recommendationSummary()}) and restart the stream before reporting lag. You can still use Custom and send a report after acknowledging the warning."
                } ?: "The Recommended preset is the safer option for lag troubleshooting.",
                color = SettingsTextMuted,
                style = MaterialTheme.typography.bodySmall,
            )
        }
    }
}

@Composable
private fun AdvancedOptionsSettings(settings: AppSettings, viewModel: OpenNowViewModel) {
    SettingSwitch(
        label = stringResource(R.string.settings_nerd_mode),
        checked = settings.nerdMode,
        description = stringResource(R.string.settings_nerd_mode_desc),
    ) {
        viewModel.updateSettings(settings.copy(nerdMode = it))
    }
}

@Composable
private fun CatalogBackgroundSettings(settings: AppSettings, viewModel: OpenNowViewModel, enabled: Boolean) {
    val choices = listOf(
        AppBackgroundChoice.Default to stringResource(R.string.setup_background_default),
        AppBackgroundChoice.Nothing to stringResource(R.string.setup_background_nothing),
        AppBackgroundChoice.Wallpaper to stringResource(R.string.settings_background_wallpaper),
        AppBackgroundChoice.SystemWallpaper to stringResource(R.string.settings_background_system_wallpaper),
    )
    ChoiceRow(
        label = stringResource(R.string.settings_background_style),
        enabled = enabled,
        options = choices.map { it.second },
        selected = choices.first { it.first == appBackgroundChoiceFor(settings) }.second,
    ) { selectedLabel ->
        choices.firstOrNull { it.second == selectedLabel }?.first?.let { choice ->
            viewModel.updateSettings(settings.withAppBackgroundChoice(choice))
        }
    }
    // Keep the choices discoverable while the backdrop is off. Choosing an image or preset turns
    // the backdrop on, so users do not have to know that the switch used to gate these controls.
    CatalogBackgroundPicker(settings = settings, onSettingsChange = viewModel::updateSettings, enabled = enabled)
}

/** Est. bandwidth a stream at [mbps] pulls per hour, shared by Settings and the in-stream panel. */
internal fun streamBitrateUsageEstimate(mbps: Float): String =
    "Est. data usage: %.1f GB/hour".format((mbps * 3600f) / (8f * 1000f))

@Composable
private fun streamPresetLabel(preset: StreamPreset): String =
    when (preset) {
        StreamPreset.Recommended -> stringResource(R.string.stream_preset_recommended)
        StreamPreset.Custom -> stringResource(R.string.stream_preset_custom)
        StreamPreset.LowDataSaver -> stringResource(R.string.stream_preset_low_data_saver)
        StreamPreset.Medium -> stringResource(R.string.stream_preset_medium)
        StreamPreset.High -> stringResource(R.string.stream_preset_high)
    }

@Composable
private fun introMusicStartModeLabel(mode: IntroMusicStartMode): String =
    when (mode) {
        IntroMusicStartMode.Muted -> stringResource(R.string.intro_music_start_muted)
        IntroMusicStartMode.Playing -> stringResource(R.string.intro_music_start_playing)
    }

@Composable
private fun appLaunchPageLabel(page: AppLaunchPage): String =
    when (page) {
        AppLaunchPage.Store -> stringResource(R.string.launch_page_store)
        AppLaunchPage.Library -> stringResource(R.string.launch_page_library)
    }

@Composable
private fun GeneralSettingsStyle(content: @Composable (expressive: Boolean) -> Unit) {
    if (LocalSpaceUiPresentation.current || LocalInterfaceStyle.current != InterfaceStyle.Material3) {
        content(false)
        return
    }
    CompositionLocalProvider(
        LocalControlSectionStyle provides controlSectionStyle().copy(grouped = false, usesCard = false, itemSpacing = 6.dp),
        LocalControlRowStyle provides controlRowStyle().copy(
            shape = RoundedCornerShape(22.dp),
            containerRest = SettingsPanelAlt,
            containerFocused = accentSurface(),
            borderRestWidth = 0.dp,
            horizontalPadding = 18.dp,
            verticalPadding = 14.dp,
            labelStyle = MaterialTheme.typography.titleMedium,
        ),
    ) { content(true) }
}

@Composable
private fun CategorySettingsSection(
    selectedCategory: SettingsCategory?,
    category: SettingsCategory,
    searchQuery: String,
    title: String,
    vararg keywords: String,
    generalIcon: ImageVector? = null,
    content: @Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    if (searchQuery.isNotBlank() || selectedCategory == null || selectedCategory == category) {
        // Keep headings in search results, but avoid repeating the page title on the first card.
        val heading = if (searchQuery.isBlank() && !LocalSpaceUiPresentation.current && title == stringResource(category.titleRes)) "" else title
        when (category) {
            SettingsCategory.General -> GeneralSettingsStyle { expressive ->
                if (generalIcon == null || !expressive) {
                    SearchableSettingsSection(searchQuery, heading, *keywords, content = content)
                } else {
                    SearchableSettingsSection(searchQuery, "", title, *keywords) {
                        Row(Modifier.padding(top = 8.dp, bottom = 4.dp),
                            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                            ExpressiveBadge(generalIcon, 36.dp)
                            Text(title, style = MaterialTheme.typography.titleLarge, color = SettingsText, fontWeight = FontWeight.Bold)
                        }
                        content()
                    }
                }
            }
            SettingsCategory.About, SettingsCategory.Account, SettingsCategory.BugReports -> {
                val style = controlSectionStyle()
                CompositionLocalProvider(
                    LocalControlSectionStyle provides if (LocalSpaceUiPresentation.current) style else
                        style.copy(grouped = false, usesCard = false, itemSpacing = 8.dp),
                ) {
                    SearchableSettingsSection(searchQuery, heading, *keywords, content = content)
                }
            }
            else -> SearchableSettingsSection(searchQuery, heading, *keywords, content = content)
        }
    }
}
