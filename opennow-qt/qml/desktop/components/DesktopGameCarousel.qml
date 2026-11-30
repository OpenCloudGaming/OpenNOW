import QtQuick
import QtQuick.Controls
import QtQuick.Effects
import OpenNOW

Item {
    id: root

    // Game and marketing slides from the catalog.
    // {kind:"game"|"marketing", title, body, image, game?, actionLabel?}
    property var slides: []
    property int currentSlide: 0
    property int selectedAction: -1
    property string gameLabel: qsTr("Featured")
    property bool autoAdvance: true

    signal playRequested(var game)
    signal detailsRequested(var game)
    signal actionPointed(int index)

    width: 1160
    height: Math.max(DesktopTokens.px(260), Math.min(DesktopTokens.px(344), Math.round(width * 5 / 16)))
    readonly property int inset: DesktopTokens.px(24)
    property real slideProgress: 0
    readonly property bool advancing: autoAdvance && visible && slides.length > 1
        && Qt.application.state === Qt.ApplicationActive && !AppController.reducedMotion
        && !controlsHover.hovered && !pager.activeFocus

    readonly property var slide: slides.length ? slides[Math.max(0, Math.min(currentSlide, slides.length - 1))] : null
    readonly property var slideGame: slide && slide.game ? slide.game : null
    readonly property int nextIndex: slides.length ? (currentSlide + 1) % slides.length : 0

    function nextSlide() {
        if (slides.length > 1)
            currentSlide = (currentSlide + 1) % slides.length
    }

    function syncCountdown() {
        if (advancing) {
            if (countdown.paused)
                countdown.resume()
            else if (!countdown.running)
                countdown.start()
        } else if (countdown.running && !countdown.paused) {
            countdown.pause()
        }
    }

    function resetCountdown() {
        countdown.stop()
        slideProgress = 0
        syncCountdown()
    }

    onSlidesChanged: {
        if (currentSlide !== 0)
            currentSlide = 0
        else
            resetCountdown()
    }
    onCurrentSlideChanged: resetCountdown()
    onAdvancingChanged: syncCountdown()
    Component.onCompleted: syncCountdown()

    NumberAnimation {
        id: countdown
        objectName: "heroCountdown"
        target: root
        property: "slideProgress"
        from: 0
        to: 1
        duration: 6000
        onFinished: root.nextSlide()
    }

    // Keep the text's contrast backing outside the effect layer. Qt's software
    // renderer cannot draw MultiEffect masks, but must still show a readable hero.
    Rectangle {
        anchors.fill: parent
        radius: 16
        color: "#0B0F1A"
    }

    Rectangle {
        id: heroMask
        anchors.fill: parent
        radius: 16
        color: "white"
        visible: false
        layer.enabled: true
    }

    Item {
        anchors.fill: parent
        layer.enabled: true
        layer.smooth: true
        layer.effect: MultiEffect {
            maskEnabled: true
            maskSource: heroMask
            maskThresholdMin: 0.25
            maskSpreadAtMin: 0.2
        }

        Repeater {
            model: root.slides
            Item {
                id: slideItem
                required property var modelData
                required property int index
                readonly property string primaryArtwork: DesktopTokens.decodeArtworkUrl(modelData.image)
                readonly property string fallbackArtwork: DesktopTokens.heroFallbackUrl(modelData.game, primaryArtwork)
                property bool usingFallback: false
                onPrimaryArtworkChanged: usingFallback = false
                anchors.fill: parent
                visible: opacity > 0
                opacity: index === root.currentSlide ? 1 : 0
                Behavior on opacity {
                    NumberAnimation {
                        duration: AppController.reducedMotion ? 0 : 240
                        easing.type: Easing.OutCubic
                    }
                }

                ArtworkSource {
                    id: slideArtwork
                    sourceUrl: slideItem.usingFallback || slideItem.primaryArtwork === ""
                        ? slideItem.fallbackArtwork : slideItem.primaryArtwork
                    active: root.visible && (slideItem.opacity > 0 || slideItem.index === root.currentSlide
                        || slideItem.index === root.nextIndex)
                    onCanUseFallbackChanged: if (canUseFallback && slideItem.fallbackArtwork !== "")
                        slideItem.usingFallback = true
                }

                Image {
                    anchors.fill: parent
                    clip: true
                    source: slideArtwork.resolvedUrl
                    onStatusChanged: slideArtwork.reportImageStatus(status, source)
                    fillMode: Image.PreserveAspectCrop
                    asynchronous: true
                    cache: true
                    sourceSize: DesktopTokens.artworkSourceSize(width, height, Screen.devicePixelRatio)
                }
            }
        }

        Rectangle {
            anchors.fill: parent
            gradient: Gradient {
                orientation: Gradient.Horizontal
                GradientStop { position: 0; color: "#E60B0F1A" }
                GradientStop { position: 0.28; color: "#B30B0F1A" }
                GradientStop { position: 0.62; color: "#330B0F1A" }
                GradientStop { position: 1; color: "transparent" }
            }
        }
        Rectangle {
            anchors.fill: parent
            gradient: Gradient {
                GradientStop { position: 0.36; color: "transparent" }
                GradientStop { position: 0.72; color: "#300B0F1A" }
                GradientStop { position: 1; color: "#990B0F1A" }
            }
        }
    }

    Rectangle {
        anchors.fill: parent
        radius: 16
        color: "transparent"
        border.width: 1
        border.color: Qt.rgba(1, 1, 1, 0.12)
    }

    Column {
        x: root.inset
        anchors.bottom: footer.top
        anchors.bottomMargin: DesktopTokens.px(16)
        width: Math.min(DesktopTokens.px(560), Math.max(0, root.width - 2 * root.inset))
        spacing: DesktopTokens.px(5)

        Text {
            text: root.slide && root.slide.kind === "marketing" ? qsTr("GEFORCE NOW") : root.gameLabel
            color: DesktopTokens.focus
            font.family: Theme.monoFont
            font.pixelSize: DesktopTokens.microSize
            font.weight: Font.Bold
            font.letterSpacing: 1.1
        }

        Text {
            width: parent.width
            text: root.slide ? String(root.slide.title || "") : ""
            textFormat: Text.PlainText
            color: "#FFFFFF"
            font.family: Theme.displayFont
            font.pixelSize: DesktopTokens.px(30)
            font.weight: Font.Black
            font.letterSpacing: -0.9
            elide: Text.ElideRight
            maximumLineCount: 2
            wrapMode: Text.WordWrap
        }

        Text {
            width: parent.width
            visible: text !== ""
            text: root.slide ? String(root.slide.body || "") : ""
            textFormat: Text.PlainText
            color: Qt.rgba(1, 1, 1, 0.72)
            font.family: Theme.bodyFont
            font.pixelSize: DesktopTokens.captionSize
            font.weight: Font.Medium
            maximumLineCount: 1
            elide: Text.ElideRight
            wrapMode: Text.WordWrap
        }
    }

    Item {
        id: footer
        x: root.inset
        width: Math.max(0, root.width - 2 * root.inset)
        anchors.bottom: parent.bottom
        anchors.bottomMargin: root.inset
        readonly property int gap: DesktopTokens.px(12)
        readonly property bool stack: actions.visible && pager.visible && actions.width + pager.width + gap > width
        height: stack ? actions.height + gap + pager.height
            : Math.max(actions.visible ? actions.height : 0, pager.visible ? pager.height : 0)

        HoverHandler { id: controlsHover }
        Row {
            id: actions
            objectName: "heroActions"
            height: DesktopTokens.px(38)
            spacing: DesktopTokens.px(8)
            visible: root.slideGame !== null

            Button {
                id: playButton
                width: Math.min(DesktopTokens.px(110), (footer.width - actions.spacing) / 2)
                height: actions.height
                padding: 0
                focusPolicy: Qt.NoFocus
                hoverEnabled: true
                Accessible.name: text
                text: qsTr("Play")
                onHoveredChanged: if (hovered) root.actionPointed(0)
                onClicked: if (root.slideGame) root.playRequested(root.slideGame)
                background: Rectangle {
                    radius: height / 2
                    color: playButton.down ? Qt.rgba(1, 1, 1, 0.82) : Qt.rgba(1, 1, 1, 0.95)
                    border.width: root.selectedAction === 0 ? 2 : 0
                    border.color: DesktopTokens.focus
                }
                contentItem: Text {
                    text: playButton.text
                    color: "#0B0F1A"
                    font.family: Theme.bodyFont
                    font.pixelSize: DesktopTokens.captionSize
                    font.weight: Font.ExtraBold
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }
            }

            Button {
                id: detailsButton
                width: Math.min(DesktopTokens.px(138), (footer.width - actions.spacing) / 2)
                height: actions.height
                padding: 0
                focusPolicy: Qt.NoFocus
                hoverEnabled: true
                Accessible.name: text
                text: qsTr("View details")
                onHoveredChanged: if (hovered) root.actionPointed(1)
                onClicked: if (root.slideGame) root.detailsRequested(root.slideGame)
                background: Rectangle {
                    radius: height / 2
                    color: detailsButton.down ? Qt.rgba(1, 1, 1, 0.16) : Qt.rgba(1, 1, 1, 0.10)
                    border.width: root.selectedAction === 1 ? 2 : 1
                    border.color: root.selectedAction === 1 ? DesktopTokens.focus : Qt.rgba(1, 1, 1, 0.18)
                }
                contentItem: Text {
                    text: detailsButton.text
                    elide: Text.ElideRight
                    color: Qt.rgba(1, 1, 1, 0.88)
                    font.family: Theme.bodyFont
                    font.pixelSize: DesktopTokens.captionSize
                    font.weight: Font.Bold
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }
            }
        }

        FocusScope {
            id: pager
            objectName: "heroPager"
            visible: root.slides.length > 1
            anchors.right: parent.right
            y: footer.stack ? actions.height + footer.gap : (parent.height - height) / 2
            width: indicators.width + DesktopTokens.px(12)
            height: DesktopTokens.px(28)

            Rectangle {
                anchors.fill: parent
                radius: height / 2
                color: "#99000000"
                border.color: "#21FFFFFF"
            }

            Row {
                id: indicators
                anchors.centerIn: parent
                spacing: 0
                Repeater {
                    model: root.slides.length
                    AbstractButton {
                        id: slideButton
                        required property int index
                        readonly property bool selected: index === root.currentSlide
                        width: DesktopTokens.px(selected ? 32 : 22)
                        height: pager.height
                        hoverEnabled: true
                        Accessible.name: String((root.slides[index] || {}).title || "")
                        Accessible.selected: selected
                        onClicked: root.currentSlide = index

                        background: Item {
                            Rectangle {
                                id: track
                                anchors.centerIn: parent
                                width: DesktopTokens.px(slideButton.selected ? 22 : 6)
                                height: DesktopTokens.px(5)
                                radius: height / 2
                                color: slideButton.selected ? Qt.alpha(DesktopTokens.focus, 0.28)
                                    : slideButton.hovered || slideButton.activeFocus ? "#CCFFFFFF" : "#61FFFFFF"

                                Rectangle {
                                    visible: slideButton.selected
                                    height: parent.height
                                    width: parent.width * (AppController.reducedMotion ? 1 : root.slideProgress)
                                    radius: Math.min(height, width) / 2
                                    color: DesktopTokens.focus
                                }
                            }
                            Rectangle {
                                anchors.fill: parent
                                anchors.margins: DesktopTokens.px(2)
                                radius: height / 2
                                color: "transparent"
                                border.color: DesktopTokens.focus
                                visible: slideButton.activeFocus
                            }
                        }
                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                    }
                }
            }
        }
    }
}
