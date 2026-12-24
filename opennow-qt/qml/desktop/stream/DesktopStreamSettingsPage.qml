pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import OpenNOW

// The in-stream editors behind the drawer's Stream quality, Picture, Mouse and Statistics rows.
// Everything except Stream quality applies to the running stream at once.
FocusScope {
    id: root
    objectName: "streamSettingsPage"
    width: 456
    height: 868
    property bool active: false
    property bool controllerHints: false
    property string page: "quality"
    signal backRequested()
    signal resumeRequested()

    readonly property var settings: ShellStore.settings || ({})
    readonly property var profile: ShellStore.negotiatedStreamProfile || ({})
    readonly property string title: page === "quality" ? qsTr("Stream quality")
        : page === "picture" ? qsTr("Picture")
        : page === "mouse" ? qsTr("Mouse and keyboard") : qsTr("Statistics")
    readonly property string upscaler: Qt.platform.os === "osx" ? "metalfx" : "fsr1"
    readonly property bool upscaling: String(settings.upscaling || "off") === upscaler

    // The quality page edits a draft: every change reconnects the stream, so they go together.
    property int draftBitrate: 75
    property string draftCodec: "auto"
    property string draftResolution: ""
    property string draftFps: ""
    readonly property int currentBitrate: Math.max(1, Math.round(ShellStore.streamBitrateMbps() || 75))
    readonly property string currentCodec: String(settings.codec || "auto")
    readonly property string currentResolution: Number(profile.width || 0) + "x" + Number(profile.height || 0)
    readonly property string currentFps: String(Number(profile.fps || 0))
    readonly property bool draftChanged: draftBitrate !== currentBitrate || draftCodec !== currentCodec
        || draftResolution !== currentResolution || draftFps !== currentFps

    function resetDraft() {
        draftBitrate = currentBitrate
        draftCodec = currentCodec
        draftResolution = currentResolution
        draftFps = currentFps
    }
    function applyDraft() {
        // An untouched ceiling keeps its exact saved value, such as 12.35 Mbps.
        const bitrate = draftBitrate === currentBitrate ? ShellStore.streamBitrateMbps() || 75 : draftBitrate
        if (ShellStore.applyStreamQuality(bitrate, draftCodec, draftResolution, draftFps))
            resumeRequested()
    }
    function save(key, value) { ShellStore.setSetting(key, value) }
    function open(name) {
        page = name
        resetDraft()
        scroll.contentY = 0
        Qt.callLater(root.focusFirst)
    }

    function controls() {
        const column = [qualityColumn, pictureColumn, mouseColumn, statsColumn].find(item => item.visible)
        const found = []
        for (const child of column ? column.children : []) {
            const control = child.control || (child.clicked ? child : null)
            if (child.visible && control && control.enabled) found.push(control)
        }
        return [backButton].concat(found)
    }
    function focusFirst() {
        if (!active) return
        const items = controls()
        ;(items[1] || backButton).forceActiveFocus()
    }
    function stepFocus(step) {
        const items = controls()
        const from = items.findIndex(item => item.activeFocus)
        const next = items[(Math.max(from, 0) + step + items.length) % items.length]
        next.forceActiveFocus()
        scroll.reveal(next)
    }

    component SectionLabel: Text {
        width: parent ? parent.width : 0
        color: DesktopTokens.textFaint
        font.family: DesktopTokens.monoFont
        font.pixelSize: 9
        font.weight: Font.Bold
        font.letterSpacing: 1.2
    }
    component Note: Text {
        width: parent ? parent.width : 0
        color: DesktopTokens.textMuted
        font.family: DesktopTokens.bodyFont; font.pixelSize: 11; font.weight: Font.DemiBold
        wrapMode: Text.WordWrap
        lineHeight: 1.2
    }
    component FactRow: Item {
        id: fact
        property string title: ""
        property string value: ""
        width: parent ? parent.width : 0
        height: 24
        Text {
            x: 6; anchors.verticalCenter: parent.verticalCenter
            text: fact.title
            color: DesktopTokens.textMuted
            font.family: DesktopTokens.bodyFont; font.pixelSize: 12; font.weight: Font.DemiBold
        }
        Text {
            anchors.right: parent.right; anchors.rightMargin: 6; anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, parent.width * 0.6)
            horizontalAlignment: Text.AlignRight
            text: fact.value
            textFormat: Text.PlainText
            color: DesktopTokens.textHigh
            font.family: DesktopTokens.bodyFont; font.pixelSize: 12; font.weight: Font.Bold
            elide: Text.ElideRight
        }
    }

    Item {
        id: header
        x: 22; y: 20
        width: parent.width - 44
        height: 44
        DesktopStreamDrawerButton {
            id: backButton
            objectName: "streamSettingsBack"
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            width: 40; height: 40; radius: 12
            text: qsTr("Back")
            description: qsTr("Back to the menu")
            onClicked: root.backRequested()
            Text {
                anchors.centerIn: parent
                anchors.horizontalCenterOffset: -1
                text: "‹"
                color: DesktopTokens.textHigh
                font.family: DesktopTokens.bodyFont; font.pixelSize: 24; font.weight: Font.Bold
            }
        }
        Text {
            anchors.left: backButton.right
            anchors.leftMargin: 12
            anchors.right: escHint.left
            anchors.rightMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            text: root.title
            color: DesktopTokens.text
            font.family: DesktopTokens.displayFont; font.pixelSize: 22; font.weight: Font.Black
            elide: Text.ElideRight
        }
        Item {
            id: escHint
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            width: escKey.visible ? escKey.implicitWidth : padBack.width
            height: 22
            KeyboardGlyph { id: escKey; visible: !root.controllerHints; shortcut: "Esc"; keySize: 20; ink: DesktopTokens.textMuted }
            ControllerGlyph { id: padBack; visible: root.controllerHints; glyph: "B"; label: ""; glyphSize: 20; spacing: 0; glyphColor: DesktopTokens.danger }
        }
    }

    Flickable {
        id: scroll
        objectName: "streamSettingsScroll"
        x: 22
        y: header.y + header.height + 14
        width: parent.width - 44
        height: footer.y - y - 12
        contentWidth: width
        contentHeight: content.height + 8
        interactive: contentHeight > height
        boundsBehavior: Flickable.StopAtBounds
        clip: true
        ScrollBar.vertical: ScrollBar {
            parent: root
            x: root.width - width - 7
            y: scroll.y
            height: scroll.height
            width: 9
            policy: root.active && scroll.interactive ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
        }
        function reveal(item) {
            if (item === backButton) { contentY = 0; return }
            const top = item.mapToItem(content, 0, 0).y - 30
            const bottom = top + item.height + 44
            if (top < contentY) contentY = Math.max(0, top)
            else if (bottom > contentY + height) contentY = Math.min(Math.max(0, contentHeight - height), bottom - height)
        }

        Item {
            id: content
            x: 4; y: 4
            width: scroll.width - 8
            height: [qualityColumn, pictureColumn, mouseColumn, statsColumn].filter(item => item.visible)
                .reduce((total, item) => total + item.height, 0)

            Column {
                id: qualityColumn
                visible: root.page === "quality"
                width: parent.width
                spacing: 14
                DesktopStreamTuneSlider {
                    objectName: "streamBitrateSlider"
                    title: qsTr("Maximum bitrate")
                    minimum: 1; maximum: 200
                    suffix: " Mbps"
                    value: root.draftBitrate
                    onCommitted: value => root.draftBitrate = value
                }
                DesktopStreamChoiceRow {
                    objectName: "streamCodecChoice"
                    title: qsTr("Codec")
                    options: ShellStore.streamCodecChoices()
                    value: root.draftCodec
                    onPicked: value => root.draftCodec = value
                }
                SectionLabel {
                    visible: resolutionChoice.visible || fpsChoice.visible
                    text: qsTr("EXPERIMENTAL · THIS SESSION ONLY")
                }
                DesktopStreamChoiceRow {
                    id: resolutionChoice
                    objectName: "streamResolutionChoice"
                    visible: options.length > 1
                    title: qsTr("Resolution")
                    options: ShellStore.streamResolutionChoices()
                    value: root.draftResolution
                    onPicked: value => root.draftResolution = value
                }
                DesktopStreamChoiceRow {
                    id: fpsChoice
                    objectName: "streamFpsChoice"
                    visible: options.length > 1
                    title: qsTr("Frame rate")
                    options: ShellStore.streamFpsChoices()
                    value: root.draftFps
                    onPicked: value => root.draftFps = value
                }
                Note {
                    visible: resolutionChoice.visible || fpsChoice.visible
                    text: qsTr("GeForce NOW never goes above the size and frame rate this session started with, and may ignore a change. To go higher, end the session and start a new one.")
                }
                Note {
                    text: qsTr("Applying reconnects the stream for a few seconds. Your game keeps running. If the new settings don't work, the previous ones come back.")
                }
                DesktopStreamDrawerButton {
                    objectName: "streamQualityApply"
                    width: parent.width; height: 46
                    enabled: root.draftChanged && ShellStore.streamQualityAvailable
                    text: qsTr("Apply")
                    fill: "#F2FFFFFF"; hoverFill: "#FFFFFFFF"; edge: "transparent"
                    onClicked: root.applyDraft()
                    Text {
                        anchors.centerIn: parent
                        text: parent.text
                        color: "#0B0F1A"
                        font.family: DesktopTokens.bodyFont; font.pixelSize: 14; font.weight: Font.Bold
                    }
                }
                DesktopStreamDrawerButton {
                    objectName: "streamQualityReset"
                    width: parent.width; height: 42
                    visible: root.draftChanged
                    text: qsTr("Undo changes")
                    onClicked: { root.resetDraft(); root.focusFirst() }
                    Text {
                        anchors.centerIn: parent
                        text: parent.text
                        color: DesktopTokens.textHigh
                        font.family: DesktopTokens.bodyFont; font.pixelSize: 13; font.weight: Font.Bold
                    }
                }
                SectionLabel { text: qsTr("FIXED FOR THIS SESSION") }
                FactRow {
                    title: qsTr("Color")
                    value: String(root.profile.colorQuality || "").replace("_420", " 4:2:0").replace("_444", " 4:4:4")
                        .replace("bit", "-bit") + (root.profile.enableHdr === true ? " · HDR" : " · SDR")
                }
                FactRow {
                    title: qsTr("Connection")
                    value: String((ShellStore.activeSession || {}).transportMode || "nvst") === "webrtc" ? "WebRTC" : "NVST"
                }
                FactRow {
                    title: qsTr("Server")
                    value: String((ShellStore.activeSession || {}).serverLocation || (ShellStore.activeSession || {}).zone || "—")
                }
            }

            Column {
                id: pictureColumn
                visible: root.page === "picture"
                width: parent.width
                spacing: 14
                DesktopStreamMenuRow {
                    objectName: "streamStretchRow"
                    glyph: "desktop-expand.svg"
                    title: qsTr("Stretch to fill")
                    subtitle: qsTr("Fill the window without black bars")
                    switchVisible: true
                    checked: root.settings.stretchToFill === true
                    onClicked: root.save("stretchToFill", !checked)
                }
                DesktopStreamMenuRow {
                    objectName: "streamUpscalingRow"
                    glyph: "desktop-sliders.svg"
                    title: root.upscaler === "metalfx" ? qsTr("MetalFX upscaling") : qsTr("FSR 1 upscaling")
                    subtitle: root.upscaler === "metalfx" ? qsTr("Sharper picture when the video is enlarged")
                        : qsTr("Sharper picture when SDR video is enlarged")
                    switchVisible: true
                    checked: root.upscaling
                    onClicked: root.save("upscaling", checked ? "off" : root.upscaler)
                }
                DesktopStreamTuneSlider {
                    objectName: "streamClaritySlider"
                    visible: root.upscaling
                    title: qsTr("Clarity")
                    maximum: 15; suffix: ""
                    value: Number(root.settings.upscalingSharpness ?? 10)
                    onCommitted: value => root.save("upscalingSharpness", value)
                }
                DesktopStreamTuneSlider {
                    objectName: "streamDenoiseSlider"
                    visible: root.upscaling && root.upscaler === "metalfx"
                    title: qsTr("Noise Reduction")
                    maximum: 20; suffix: ""
                    value: Number(root.settings.upscalingDenoise ?? 0)
                    onCommitted: value => root.save("upscalingDenoise", value)
                }
            }

            Column {
                id: mouseColumn
                visible: root.page === "mouse"
                width: parent.width
                spacing: 14
                DesktopStreamTuneSlider {
                    objectName: "streamMouseSensitivity"
                    title: qsTr("Mouse sensitivity")
                    minimum: 10; maximum: 300; step: 5
                    value: Math.round(Number(root.settings.mouseSensitivity || 1) * 100)
                    onCommitted: value => root.save("mouseSensitivity", value / 100)
                }
                DesktopStreamTuneSlider {
                    objectName: "streamMouseAcceleration"
                    title: qsTr("Mouse acceleration")
                    note: value <= 1 ? qsTr("OFF") : ""
                    minimum: 1; maximum: 150
                    value: Number(root.settings.mouseAcceleration || 1)
                    onCommitted: value => root.save("mouseAcceleration", value)
                }
                Note { text: qsTr("Used while a game captures the mouse, such as when you look around. The pointer in menus keeps its normal speed.") }
                DesktopStreamMenuRow {
                    objectName: "streamClipboardRow"
                    glyph: "desktop-pencil.svg"
                    title: qsTr("Clipboard paste")
                    subtitle: Qt.platform.os === "osx" ? qsTr("Paste local text with Command+V") : qsTr("Paste local text with Ctrl+V")
                    switchVisible: true
                    checked: root.settings.clipboardPaste === true
                    onClicked: root.save("clipboardPaste", !checked)
                }
            }

            Column {
                id: statsColumn
                visible: root.page === "stats"
                width: parent.width
                spacing: 14
                DesktopStreamChoiceRow {
                    objectName: "streamStatsPosition"
                    title: qsTr("Position")
                    options: [{label: qsTr("Top left"), value: "top-left"}, {label: qsTr("Top right"), value: "top-right"},
                        {label: qsTr("Bottom left"), value: "bottom-left"}, {label: qsTr("Bottom right"), value: "bottom-right"}]
                    value: String(root.settings.statsOverlayPosition || "top-right")
                    onPicked: value => root.save("statsOverlayPosition", value)
                }
                DesktopStreamTuneSlider {
                    objectName: "streamStatsScale"
                    title: qsTr("Overlay scale")
                    minimum: 85; maximum: 150; step: 5
                    value: Math.round(Number(root.settings.statsOverlayScale || 1) * 100)
                    onCommitted: value => root.save("statsOverlayScale", value / 100)
                }
                DesktopStreamTuneSlider {
                    objectName: "streamStatsOpacity"
                    title: qsTr("Background opacity")
                    minimum: 40; maximum: 100; step: 5
                    value: Number(root.settings.statsOverlayOpacity || 85)
                    onCommitted: value => root.save("statsOverlayOpacity", value)
                }
                SectionLabel { text: qsTr("SHOW") }
                Repeater {
                    model: [
                        {key: "statsShowFps", label: qsTr("Stream FPS")},
                        {key: "statsShowPing", label: qsTr("Ping")},
                        {key: "statsShowLatency", label: qsTr("Latency")},
                        {key: "statsShowBitrate", label: qsTr("Bitrate")},
                        {key: "statsShowPacketLoss", label: qsTr("Packet loss")},
                        {key: "statsShowJitter", label: qsTr("Jitter")},
                        {key: "statsShowDrops", label: qsTr("Frame drops")},
                        {key: "statsShowDecode", label: qsTr("Decode time")},
                        {key: "statsShowGraphs", label: qsTr("Live graphs")},
                        {key: "statsShowVideo", label: qsTr("Codec and video format")},
                        {key: "statsShowRegion", label: qsTr("Stream region and rig")},
                        {key: "statsShowClock", label: qsTr("Timer in statistics overlay")}
                    ]
                    delegate: DesktopStreamDrawerButton {
                        id: metric
                        required property var modelData
                        objectName: "streamMetric-" + modelData.key
                        width: statsColumn.width; height: 42
                        text: modelData.label
                        checked: root.settings[modelData.key] !== false
                        Accessible.checkable: true
                        Accessible.checked: checked
                        onClicked: root.save(modelData.key, !checked)
                        Text {
                            x: 14; anchors.verticalCenter: parent.verticalCenter
                            width: parent.width - 90
                            text: metric.text
                            color: DesktopTokens.textHigh; elide: Text.ElideRight
                            font.family: DesktopTokens.bodyFont; font.pixelSize: 13; font.weight: Font.Bold
                        }
                        DesktopSettingsToggle {
                            anchors.right: parent.right; anchors.rightMargin: 12
                            anchors.verticalCenter: parent.verticalCenter
                            scale: 0.85
                            focusPolicy: Qt.NoFocus
                            checked: metric.checked
                            onValueChangedByUser: metric.clicked()
                        }
                    }
                }
            }
        }
    }

    Row {
        id: footer
        x: 22
        y: parent.height - height - 18
        spacing: 16
        DesktopKeyHint { visible: !root.controllerHints; keyText: "↑ ↓"; shortcut: "Up+Down"; label: qsTr("Move"); compact: true }
        DesktopKeyHint { visible: !root.controllerHints; keyText: "← →"; shortcut: "Left+Right"; label: qsTr("Adjust"); compact: true }
        DesktopKeyHint { visible: !root.controllerHints; keyText: "Esc"; label: qsTr("Back"); compact: true }
        ControllerGlyph { visible: root.controllerHints; glyph: "A"; label: qsTr("Select"); glyphSize: 18; labelPixelSize: 11; labelWeight: Font.DemiBold; glyphColor: DesktopTokens.mint }
        ControllerGlyph { visible: root.controllerHints; glyph: "B"; label: qsTr("Back"); glyphSize: 18; labelPixelSize: 11; labelWeight: Font.DemiBold; glyphColor: DesktopTokens.danger }
    }

    Keys.onPressed: event => {
        if (event.key === Qt.Key_Escape || event.key === Qt.Key_Back) root.backRequested()
        else if (event.key === Qt.Key_Tab || event.key === Qt.Key_Down) root.stepFocus(1)
        else if (event.key === Qt.Key_Backtab || event.key === Qt.Key_Up) root.stepFocus(-1)
        else return
        event.accepted = true
    }
}
