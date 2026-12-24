import QtQuick
import QtQuick.Controls
import OpenNOW

Column {
    id: page
    objectName: "desktopStreamSettings"
    required property real availableWidth
    required property var settingsScreen
    required property Component statsSettingsPageComponent
    property bool statisticsOpen: false
    Component.onCompleted: ShellStore.ensureFrameGenerationGpu()
    // The smoke harness (--smoke-frame-generation-dialog) opens the dialog over a seeded measurement.
    function openFrameGenerationDialog() { frameGenerationDialog.openFromSettings() }
    DesktopFrameGenerationTestDialog { id: frameGenerationDialog }

    width: page.availableWidth; spacing: DesktopTokens.px(12)
    DesktopSettingsPanel {
        width: parent.width; paperStyle: true
        DesktopSettingsSection { text: qsTr("STREAM QUALITY") }
        DesktopSettingsResolution {
            width: parent.width; items: page.settingsScreen.resolutionItems()
            value: page.settingsScreen.currentResolutionValue()
            onSelected: value => page.settingsScreen.setSetting("resolution", value)
        }
        DesktopSettingsRow {
            width: parent.width; paperStyle: true; glyph: "speed"; title: qsTr("Frame rate")
            description: page.settingsScreen.fpsEntitlementNote()
            DesktopSettingsSegmented {
                objectName: "desktopFrameRateControl"
                readonly property var canonical: ShellStore.canonicalFpsValues().map(value => String(value))
                readonly property string current: Number(page.settingsScreen.valueSetting("fps",60)) === 0 ? "AUTO" : String(page.settingsScreen.valueSetting("fps",60))
                options: canonical.indexOf(current) >= 0 ? canonical : [current].concat(canonical)
                optionWidth: 50; selectedIndex: options.indexOf(current)
                disabledValues: page.settingsScreen.lockedFpsValues(); disabledHint: page.settingsScreen.fpsLockedHint()
                onSelected: (index,value) => page.settingsScreen.setSetting("fps",value === "AUTO" ? 0 : Number(value))
            }
        }
        DesktopSettingsRow {
            width: parent.width; paperStyle: true; glyph: "wave"; title: qsTr("Bitrate"); description: qsTr("Maximum requested bitrate")
            DesktopSettingsSlider {
                from: 0.22; to: 200; stepSize: 0.01; decimals: 2
                value: Number(page.settingsScreen.valueSetting("maxBitrateMbps",75)); suffix: " Mbps"
                onCommitted: value => page.settingsScreen.setSetting("maxBitrateMbps", Math.round(value * 100) / 100)
            }
        }
        DesktopSettingsRow {
            objectName: "codecSettingsRow"
            width: parent.width; paperStyle: true; glyph: "chip"; title: qsTr("Codec")
            description: ShellStore.streamerDetectionMessage
            DesktopSettingsSegmented {
                options: [{label:qsTr("Auto"),value:"auto"},{label:"AV1",value:"av1",enabled:ShellStore.codecAvailable("av1") && !ShellStore.codecDisabledByProfile("av1")},{label:"H.265",value:"h265",enabled:ShellStore.codecAvailable("h265") && !ShellStore.codecDisabledByProfile("h265")},{label:"H.264",value:"h264",enabled:ShellStore.codecAvailable("h264") && !ShellStore.codecDisabledByProfile("h264")}]
                disabledHint: qsTr("Not supported by the detected decoder or the selected color quality")
                optionWidth: 64; selectedIndex: options.findIndex(item => item.value === page.settingsScreen.valueSetting("codec","auto"))
                onSelected: (index,item) => page.settingsScreen.setChoice("codec",item.value)
            }
        }
        DesktopSettingsHevcHelp {
            width: parent.width
            runtimeReady: ShellStore.nativeRuntimeReady
            capabilities: ShellStore.nativeRuntimeCapabilities
            onOpenStoreRequested: url => Qt.openUrlExternally(url)
        }
        DesktopSettingsRow {
            width: parent.width; paperStyle: true; glyph: "sun"; title: qsTr("HDR")
            description: ShellStore.settingsOwnerState.hdrCapabilityDescription(HdrOutput.supported, HdrOutput.status)
                + (HdrOutput.supported && ShellStore.hdrDecoderAvailable() && ShellStore.tenBitAllowedByMembership()
                    ? " " + qsTr("Games without HDR stream in SDR; you get a short note the first time.") : "")
            DesktopSettingsToggle {
                objectName: "enableHdrToggle"
                checked: page.settingsScreen.boolSetting("enableHdr", false)
                enabled: ((HdrOutput.supported && ShellStore.hdrDecoderAvailable()) || checked) && (ShellStore.tenBitAllowedByMembership() || checked)
                opacity: enabled ? 1 : 0.45
                Accessible.name: qsTr("HDR")
                onValueChangedByUser: value => page.settingsScreen.setSetting("enableHdr", value)
            }
        }
        DesktopSettingsChoice {
            objectName: "colorQualityChoice"
            width: parent.width; glyph: "sun"; title: qsTr("Color quality")
            description: page.settingsScreen.colorQualityFooter(); showDivider: false
            items: ShellStore.settingsOwnerState.colorQualityItems
            value: page.settingsScreen.valueSetting("colorQuality", "8bit_420")
            onSelected: value => page.settingsScreen.setChoice("colorQuality", value)
        }
    }
    DesktopSettingsPanel {
        width: parent.width; paperStyle: true
        DesktopSettingsSection { text: qsTr("PICTURE") }
        DesktopSettingsRow {
            width: parent.width; paperStyle: true; glyph: "monitor"; title: qsTr("Stretch to fill")
            description: qsTr("Fill the window without black bars when its shape differs from the stream.")
            DesktopSettingsToggle {
                objectName: "stretchToFillToggle"
                checked: page.settingsScreen.boolSetting("stretchToFill", false)
                Accessible.name: qsTr("Stretch to fill")
                onValueChangedByUser: value => page.settingsScreen.setSetting("stretchToFill", value)
            }
        }
        DesktopSettingsRow {
            objectName: "upscalingSettingsRow"
            width: parent.width; paperStyle: true; glyph: "monitor"; title: qsTr("Upscaling")
            description: Qt.platform.os === "osx"
                ? qsTr("Spatial upscaling for enlarged video. Uses extra GPU time; falls back to normal scaling when MetalFX is unavailable.")
                : qsTr("FSR 1 upscales enlarged SDR video on the GPU. Uses extra GPU time; HDR and unavailable effects use normal scaling.")
            DesktopSettingsSegmented {
                objectName: "upscalingSelector"
                readonly property string mode: Qt.platform.os === "osx" ? "metalfx" : "fsr1"
                readonly property string current: String(page.settingsScreen.valueSetting("upscaling", "off")) === mode ? mode : "off"
                options: [{label: qsTr("Off"), value: "off"}, {label: Qt.platform.os === "osx" ? "MetalFX" : "FSR 1", value: mode}]
                optionWidth: 90; selectedIndex: options.findIndex(item => item.value === current)
                onSelected: (index,item) => page.settingsScreen.setSetting("upscaling", item.value)
            }
        }
        DesktopSettingsRow {
            objectName: "upscalingSharpnessRow"
            enabled: page.settingsScreen.valueSetting("upscaling", "off") === (Qt.platform.os === "osx" ? "metalfx" : "fsr1")
            visible: enabled
            width: parent.width; paperStyle: true; glyph: "sun"; title: qsTr("Clarity")
            description: Qt.platform.os === "osx"
                ? qsTr("Sharpen details before MetalFX upscaling. Set to 0 to disable.")
                : qsTr("Sharpen details after FSR 1 upscaling. Set to 0 to disable.")
            DesktopSettingsSlider {
                objectName: "upscalingSharpnessSlider"
                accessibleName: qsTr("Clarity")
                from: 0; to: 15; stepSize: 1; suffix: ""
                value: Number(page.settingsScreen.valueSetting("upscalingSharpness", 10))
                onCommitted: value => page.settingsScreen.setSetting("upscalingSharpness", Math.round(value))
            }
        }
        DesktopSettingsRow {
            objectName: "upscalingDenoiseRow"
            enabled: Qt.platform.os === "osx" && page.settingsScreen.valueSetting("upscaling", "off") === "metalfx"
            visible: enabled
            width: parent.width; paperStyle: true; glyph: "drop"; title: qsTr("Noise Reduction")
            description: qsTr("Smooth noise before MetalFX upscaling. Set to 0 to disable.")
            DesktopSettingsSlider {
                objectName: "upscalingDenoiseSlider"
                accessibleName: qsTr("Noise Reduction")
                from: 0; to: 20; stepSize: 1; suffix: ""
                value: Number(page.settingsScreen.valueSetting("upscalingDenoise", 0))
                onCommitted: value => page.settingsScreen.setSetting("upscalingDenoise", Math.round(value))
            }
        }
    }
    DesktopSettingsPanel {
        width: parent.width; paperStyle: true
        DesktopSettingsSection { text: qsTr("LATENCY") }
        DesktopSettingsRow {
            width: parent.width; paperStyle: true; glyph: "bolt"; title: qsTr("Reflex low latency")
            description: qsTr("When the game supports it"); showDivider: false
            DesktopSettingsToggle { checked: page.settingsScreen.boolSetting("enableCloudGsync",false); onValueChangedByUser: value => page.settingsScreen.setSetting("enableCloudGsync",value) }
        }
    }
    DesktopSettingsPanel {
        width: parent.width; paperStyle: true
        DesktopSettingsSection { text: qsTr("SESSION") }
        DesktopSettingsRow {
            width: parent.width; paperStyle: true; glyph: "monitor"; title: qsTr("Fullscreen when session is ready")
            description: qsTr("Automatically enter fullscreen when your session is ready. F11 toggles fullscreen during play.")
            showDivider: false
            DesktopSettingsToggle {
                objectName: "autoFullScreenToggle"
                checked: page.settingsScreen.boolSetting("autoFullScreen", true)
                Accessible.name: qsTr("Fullscreen when session is ready")
                onValueChangedByUser: value => page.settingsScreen.setSetting("autoFullScreen", value)
            }
        }
    }
    DesktopSettingsPanel {
        width: parent.width; paperStyle: true
        DesktopSettingsRow {
            objectName: "statisticsOverlaySection"
            width: parent.width; paperStyle: true; glyph: "speed"; title: qsTr("Statistics overlay")
            expandable: true; expanded: page.statisticsOpen; showDivider: false
            onExpansionRequested: page.statisticsOpen = !page.statisticsOpen
        }
    }
    DesktopSettingsDisclosure {
        objectName: "streamStatsDisclosure"
        width: parent.width; expanded: page.statisticsOpen
        sourceComponent: page.statsSettingsPageComponent
    }
    DesktopSettingsAdvanced {
        detail: qsTr("Decoder · Frame generation · DLSS · Session extras")
        expanded: page.settingsScreen.advancedOpen
        onClicked: page.settingsScreen.advancedOpen = !page.settingsScreen.advancedOpen
    }
    DesktopSettingsDisclosure {
        width: parent.width; expanded: page.settingsScreen.advancedOpen
        sourceComponent: Column {
            width: page.availableWidth; spacing: DesktopTokens.px(12)
            DesktopSettingsPanel {
                width: parent.width; paperStyle: true
                DesktopSettingsSection { text: qsTr("DECODER AND NETWORK") }
                DesktopSettingsChoice {
                    objectName: "streamBackendChoice"
                    width: parent.width; glyph: "chip"; title: qsTr("Video backend")
                    description: Qt.platform.os === "windows"
                        ? qsTr("Auto uses DX11 hardware decoding. DX12 and Vulkan texture sharing are not supported by the Windows stream view yet. Applies to the next stream.")
                        : qsTr("Choose a supported decoder. Auto never falls back to software. Applies to the next stream.")
                    items: ShellStore.videoBackendItems()
                    value: page.settingsScreen.valueSetting("nativeVideoBackend", "auto")
                    onSelected: value => page.settingsScreen.setSetting("nativeVideoBackend", value)
                }
                DesktopSettingsChoice {
                    objectName: "graphicsProcessorSelector"
                    visible: GraphicsDevices.selectorVisible
                    width: parent.width
                    title: qsTr("Graphics processor")
                    description: GraphicsDevices.savedDeviceUnavailable
                        ? qsTr("Saved GPU unavailable; using the first GPU that can hardware-decode. Changes apply after restarting OpenNOW.")
                        : qsTr("Automatic uses the first GPU that can hardware-decode and lists each GPU's codecs. The same GPU decodes and displays. Changes apply after restarting OpenNOW.")
                    glyph: "monitor"
                    items: GraphicsDevices.choices
                    maximumColumns: 2
                    readonly property string preferredId: String(page.settingsScreen.valueSetting("windowsGpuDeviceId", ""))
                    value: items.some(item => item.value === preferredId && !item.disabled) ? preferredId : ""
                    onSelected: value => ShellStore.setSetting("windowsGpuDeviceId", value)
                }
                DesktopSettingsRow {
                    width: parent.width; paperStyle: true; glyph: "drop"; title: qsTr("Save bandwidth")
                    description: qsTr("Lets the server trade resolution and image quality for a steadier frame rate when your connection cannot sustain the selected profile. Off requests no dynamic adjustment. Applies to new sessions.")
                    DesktopSettingsToggle {
                        objectName: "saveBandwidthToggle"
                        checked: page.settingsScreen.boolSetting("saveBandwidth", false)
                        Accessible.name: qsTr("Save bandwidth")
                        onValueChangedByUser: value => page.settingsScreen.setSetting("saveBandwidth", value)
                    }
                }
            }
            DesktopSettingsPanel {
                width: parent.width; paperStyle: true
                DesktopSettingsSection { text: qsTr("FRAME GENERATION") }
                DesktopSettingsRow {
                    objectName: "frameGenerationTestRow"
                    width: parent.width; paperStyle: true; glyph: "check"; title: qsTr("Frame generation capability test")
                    description: ShellStore.frameGenerationTestDescription()
                    DesktopSettingsButton {
                        objectName: "frameGenerationTestButton"
                        compact: true
                        enabled: !FrameGenerationBenchmark.running
                        text: FrameGenerationBenchmark.running ? qsTr("Testing…") : qsTr("Run test")
                        onClicked: frameGenerationDialog.openFromSettings()
                    }
                    AbstractButton {
                        id: framegenLink
                        objectName: "framegenGitHubLink"
                        implicitWidth: DesktopTokens.px(30); implicitHeight: DesktopTokens.px(30)
                        hoverEnabled: true
                        Accessible.name: qsTr("FlyHigh engine on GitHub")
                        ToolTip.visible: hovered
                        ToolTip.text: qsTr("FlyHigh engine on GitHub")
                        background: Rectangle {
                            radius: DesktopTokens.px(9)
                            color: framegenLink.down || framegenLink.hovered ? DesktopTokens.raisedStrong : "transparent"
                            border.width: 1
                            border.color: framegenLink.hovered || framegenLink.activeFocus ? Theme.seam : "transparent"
                        }
                        contentItem: Item {
                            DesktopSettingsIcon {
                                glyph: "github"; ink: Theme.label
                                width: DesktopTokens.px(18); height: DesktopTokens.px(18)
                                anchors.centerIn: parent
                            }
                        }
                        onClicked: AppController.openExternalUrl("https://github.com/getflyhigh/flyhigh-engine")
                    }
                }
                DesktopSettingsRow {
                    objectName: "frameGenerationRow"
                    width: parent.width; paperStyle: true; glyph: "speed"; title: qsTr("Frame generation")
                    badge: qsTr("Experimental")
                    description: ShellStore.frameGenerationDescription() + "\n" + ShellStore.frameGenerationEngineNotice()
                    enabled: ShellStore.frameGenerationUnlocked()
                    opacity: enabled ? 1 : 0.45
                    DesktopSettingsSegmented {
                        objectName: "frameGenerationMode"
                        optionObjectNamePrefix: "frameGenerationMode-"
                        readonly property string mode: ShellStore.frameGenerationMode()
                        options: [{label: qsTr("Off"), value: "off"}, {label: qsTr("Multiplier"), value: "multiplier"},
                                  {label: qsTr("Target FPS"), value: "target"}, {label: qsTr("Display"), value: "display"}]
                        optionWidth: 86; selectedIndex: Math.max(0, options.findIndex(item => item.value === mode))
                        onSelected: (index,item) => ShellStore.selectFrameGenerationMode(item.value)
                    }
                }
                DesktopSettingsRow {
                    objectName: "frameGenerationMultiplierRow"
                    visible: ShellStore.frameGenerationMode() === "multiplier"
                    width: parent.width; paperStyle: true; glyph: "speed"; title: qsTr("Multiplier")
                    description: ShellStore.frameGenerationMultiplierDescription()
                    enabled: ShellStore.frameGenerationUnlocked()
                    opacity: enabled ? 1 : 0.45
                    DesktopSettingsSegmented {
                        objectName: "frameGenerationLevels"
                        readonly property int factor: ShellStore.frameGenerationRequestedFactor()
                        options: [{label: qsTr("2×"), value: "2x"}, {label: qsTr("3×"), value: "3x"}, {label: qsTr("4×"), value: "4x"}]
                        optionWidth: 48; selectedIndex: factor >= 2 ? factor - 2 : -1
                        disabledValues: ShellStore.frameGenerationLockedValues()
                        disabledHint: ShellStore.frameGenerationLockedHint()
                        onSelected: (index,item) => ShellStore.selectFrameGenerationLevel(item.value)
                    }
                }
                DesktopSettingsRow {
                    objectName: "frameGenerationTargetRow"
                    visible: ShellStore.frameGenerationMode() === "target"
                    width: parent.width; paperStyle: true; glyph: "speed"; title: qsTr("Output rate")
                    description: ShellStore.frameGenerationTargetDescription()
                    enabled: ShellStore.frameGenerationUnlocked()
                    opacity: enabled ? 1 : 0.45
                    DesktopSettingsSegmented {
                        objectName: "frameGenerationTarget"
                        optionObjectNamePrefix: "frameGenerationTarget-"
                        readonly property var targets: ShellStore.frameGenerationTargetOptions()
                        readonly property int current: Number(page.settingsScreen.valueSetting("frameGenerationTargetFps", 0))
                        options: targets.map(option => ({label: option.label, value: option.value, enabled: option.enabled}))
                        optionWidth: 52
                        selectedIndex: options.findIndex(item => item.value === current)
                        disabledHint: ShellStore.frameGenerationLockedHint()
                        onSelected: (index,item) => ShellStore.selectFrameGenerationTarget(item.value)
                    }
                }
                DesktopSettingsRow {
                    objectName: "frameGenerationDisplayRow"
                    width: parent.width; paperStyle: true; glyph: "monitor"; title: qsTr("Display refresh override")
                    description: ShellStore.frameGenerationDisplayDescription()
                    DesktopSettingsSegmented {
                        objectName: "frameGenerationDisplayHz"
                        optionObjectNamePrefix: "frameGenerationDisplay-"
                        readonly property int current: Number(page.settingsScreen.valueSetting("frameGenerationDisplayHz", 0))
                        options: [{label: qsTr("Auto"), value: 0}].concat(
                            ShellStore.frameGenerationDisplayChoices().map(hz => ({label: String(hz), value: hz})))
                        optionWidth: 44
                        selectedIndex: Math.max(0, options.findIndex(item => item.value === current))
                        onSelected: (index,item) => ShellStore.selectFrameGenerationDisplayHz(item.value)
                    }
                }
            }
            DesktopSettingsDlssOverrides {
                width: parent.width
                settingsScreen: page.settingsScreen
            }
            DesktopSettingsPanel {
                width: parent.width; paperStyle: true
                DesktopSettingsSection { text: qsTr("SESSION EXTRAS") }
                DesktopSettingsRow {
                    width: parent.width; paperStyle: true; glyph: "controller"; title: qsTr("Steam Deck identity"); description: qsTr("Unlock Deck resolutions and 90 FPS · refreshes entitlements")
                    DesktopSettingsToggle { checked: page.settingsScreen.boolSetting("identifyAsSteamDeck",false); onValueChangedByUser: value => page.settingsScreen.setSetting("identifyAsSteamDeck",value) }
                }
                DesktopSettingsRow {
                    width: parent.width; paperStyle: true; glyph: "controller"; title: qsTr("Steam Big Picture mode")
                    description: qsTr("Request gamepad-friendly launchers such as Steam Big Picture. Applies to new GeForce NOW sessions only.")
                    DesktopSettingsToggle {
                        objectName: "steamBigPictureToggle"
                        checked: page.settingsScreen.boolSetting("steamBigPictureMode", false)
                        onValueChangedByUser: value => page.settingsScreen.setSetting("steamBigPictureMode", value)
                    }
                }
                DesktopSettingsRow {
                    width: parent.width; paperStyle: true; glyph: "controller"; title: qsTr("Persistent in-game settings")
                    description: qsTr("Keep your in-game graphics settings between sessions for supported games and memberships. Applies to new sessions.")
                    DesktopSettingsToggle {
                        objectName: "persistentInGameSettingsToggle"
                        checked: page.settingsScreen.boolSetting("enablePersistingInGameSettings", true)
                        Accessible.name: qsTr("Persistent in-game settings")
                        onValueChangedByUser: value => page.settingsScreen.setSetting("enablePersistingInGameSettings", value)
                    }
                }
                DesktopSettingsRow {
                    width: parent.width; paperStyle: true; glyph: "info"
                    title: qsTr("Background stream reminder")
                    description: qsTr("Request taskbar or dock attention every 5 minutes while a stream runs in the background. Availability depends on your desktop. Does not prevent AFK timeouts.")
                    DesktopSettingsToggle {
                        objectName: "backgroundStreamReminderToggle"
                        checked: page.settingsScreen.valueSetting("backgroundStreamReminder", false) === true
                        onValueChangedByUser: value => page.settingsScreen.setSetting("backgroundStreamReminder", value)
                    }
                }
                DesktopSettingsRow {
                    objectName: "antiAfkIndicatorRow"
                    width: parent.width; paperStyle: true; glyph: "info"; title: qsTr("Anti-AFK indicator")
                    description: qsTr("Show the ANTI-AFK ON badge while Anti-AFK is enabled during streaming.")
                    showDivider: !page.settingsScreen.boolSetting("showAntiAfkIndicator", true)
                    DesktopSettingsToggle {
                        objectName: "antiAfkIndicatorToggle"
                        checked: page.settingsScreen.boolSetting("showAntiAfkIndicator", true)
                        Accessible.name: qsTr("Anti-AFK indicator")
                        onValueChangedByUser: value => page.settingsScreen.setSetting("showAntiAfkIndicator", value)
                    }
                }
                DesktopSettingsRow {
                    objectName: "antiAfkReminderRow"
                    visible: !page.settingsScreen.boolSetting("showAntiAfkIndicator", true)
                    width: parent.width; paperStyle: true; glyph: "info"; title: qsTr("Anti-AFK reminder")
                    description: qsTr("With the indicator off, briefly show it again at this interval.")
                    DesktopSettingsSegmented {
                        objectName: "antiAfkReminderIntervalSelector"
                        readonly property int current: Number(page.settingsScreen.valueSetting("antiAfkReminderEveryMinutes", 15))
                        options: [5, 10, 15, 30, 60].map(value => ({label: qsTr("%1 min").arg(value), value: value}))
                        optionWidth: 56; selectedIndex: options.findIndex(item => item.value === current)
                        onSelected: (index,item) => page.settingsScreen.setSetting("antiAfkReminderEveryMinutes", item.value)
                    }
                }
                DesktopSettingsRow {
                    objectName: "antiAfkReminderDurationRow"
                    visible: !page.settingsScreen.boolSetting("showAntiAfkIndicator", true)
                    width: parent.width; paperStyle: true; glyph: "info"; title: qsTr("Anti-AFK reminder duration")
                    description: qsTr("How long each periodic Anti-AFK activation reminder stays visible.")
                    showDivider: false
                    DesktopSettingsSegmented {
                        objectName: "antiAfkReminderDurationSelector"
                        readonly property int current: Number(page.settingsScreen.valueSetting("antiAfkReminderDurationSeconds", 5))
                        options: [2, 3, 5, 8, 10].map(value => ({label: qsTr("%1 s").arg(value), value: value}))
                        optionWidth: 48; selectedIndex: options.findIndex(item => item.value === current)
                        onSelected: (index,item) => page.settingsScreen.setSetting("antiAfkReminderDurationSeconds", item.value)
                    }
                }
            }
        }
    }
}
