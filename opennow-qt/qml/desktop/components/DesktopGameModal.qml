import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Window
import OpenNOW

FocusScope {
    id: root
    property var game: ShellStore.selectedGame
    signal closeRequested()
    signal playRequested()
    signal variantSelected(int index)
    objectName: "desktopGameModal"
    property bool opened: false
    visible: reveal.present
    enabled: opened
    focus: opened
    // Whether the dialog shows this game's stream settings in place of its details.
    property bool streamSettingsOpen: false
    onOpenedChanged: if (opened) {
        streamSettingsOpen = false
        Qt.callLater(() => { if (root.opened) primaryAction.forceActiveFocus() })
    }
    onGameChanged: streamSettingsOpen = false
    MotionProgress { id: reveal; objectName: "gameDetailsMotion"; shown: root.opened }

    readonly property int gutter: DesktopTokens.px(32)
    readonly property int dialogWidth: Math.min(DesktopTokens.px(760), Math.max(0, width - gutter * 2))
    readonly property int maximumDialogHeight: Math.max(0, height - gutter * 2)
    readonly property int dialogHeight: Math.min(maximumDialogHeight, Math.ceil(detailsColumn.implicitHeight))
    // What the next launch of this game requests: the global settings with its overrides on top.
    readonly property var streamSettings: ShellStore.effectiveStreamSettings(root.game)
    readonly property bool customStreamSettings: ShellStore.hasGameStreamOverride(root.game)
    readonly property var selectedVariant: {
        const game = root.game
        if (!game)
            return null
        const variants = game.variants || []
        if (!variants.length)
            return null
        const index = Number(game.selectedVariantIndex || 0)
        return index >= 0 && index < variants.length ? variants[index] : null
    }
    readonly property bool gameAvailable: {
        const game = root.game
        if (!game)
            return false
        return ShellStore.selectedLaunchDecision.status === "ready"
    }
    readonly property var features: DesktopTokens.gameFeatures(root.game)
    readonly property bool lockedByMembership: ShellStore.gameLockedByMembership(root.game)
    readonly property string lastPlayedText: {
        const game = root.game
        if (!game)
            return qsTr("—")
        if (game.lastPlayedLabel)
            return String(game.lastPlayedLabel)
        const raw = String(game.lastPlayed || (root.selectedVariant && root.selectedVariant.lastPlayedDate) || "")
        if (!raw)
            return qsTr("Not played yet")
        return DesktopTokens.relativeLastPlayed(raw, Date.now()) || qsTr("—")
    }
    readonly property string storesText: {
        const game = root.game
        if (!game)
            return qsTr("—")
        const fromStores = game.availableStores || []
        const stores = fromStores.length
            ? fromStores
            : (game.variants || []).map(variant => variant && variant.store).filter(Boolean)
        return stores.length ? stores.join(" · ") : qsTr("—")
    }
    readonly property string membershipText: {
        const sub = ShellStore.subscription
        if (sub && sub.membershipTier)
            return String(sub.membershipTier).toUpperCase()
        const user = ShellStore.authSession && ShellStore.authSession.user
        if (user && user.membershipTier)
            return String(user.membershipTier).toUpperCase()
        return ""
    }
    readonly property string resolutionText: {
        const raw = String(root.streamSettings.resolution || "")
        if (raw.indexOf("x") > 0) {
            const height = Number(raw.split("x")[1])
            if (height >= 2160)
                return "4K"
            if (height > 0)
                return height + "p"
        }
        return raw || qsTr("Auto")
    }
    readonly property string fpsText: {
        const fps = Number(root.streamSettings.fps || 0)
        return fps > 0 ? qsTr("%1 fps").arg(fps) : qsTr("Auto")
    }
    readonly property string codecText: {
        const codec = String(root.streamSettings.codec || "")
        if (!codec || codec.toLowerCase() === "auto")
            return qsTr("Auto")
        return codec.toUpperCase()
    }
    readonly property string regionText: {
        const region = String(root.streamSettings.region || "")
        return region ? region.toUpperCase() : qsTr("AUTOMATIC REGION")
    }
    readonly property string friendsNote: {
        const caps = ShellStore.socialCapabilities || ({})
        if (!caps.friendsAvailable && caps.reason)
            return String(caps.reason)
        return qsTr("Friends activity is not available from GeForce NOW")
    }
    readonly property var badgeLabels: {
        const game = root.game
        const labels = []
        const seen = {}
        function add(label) {
            const text = String(label || "").trim()
            const key = text.toUpperCase()
            if (!text || seen[key])
                return
            seen[key] = true
            labels.push(text)
        }
        if (!game)
            return labels
        if (root.gameAvailable)
            add(qsTr("READY TO PLAY"))
        else if (game.playabilityState)
            add(String(game.playabilityState).replace(/_/g, " "))
        const playType = String(game.playType || "").replace(/_/g, " ")
        if (playType && playType.toUpperCase() !== "READY TO PLAY")
            add(playType)
        const controls = game.supportedControls || []
        for (let i = 0; i < controls.length; ++i) {
            const control = String(controls[i] || "").toUpperCase()
            if (control === "GAMEPAD")
                add(qsTr("CONTROLLER"))
            else if (control === "KEYBOARD_MOUSE" || control === "KEYBOARD AND MOUSE")
                add(qsTr("KEYBOARD"))
            else if (control)
                add(control.replace(/_/g, " "))
        }
        if (root.features.indexOf("rtx") >= 0)
            add("RTX")
        if (root.features.indexOf("hdr") >= 0)
            add(qsTr("HDR"))
        if (root.features.indexOf("reflex") >= 0)
            add(qsTr("REFLEX"))
        if (root.features.indexOf("dlss") >= 0)
            add("DLSS")
        if (game.membershipTierLabel)
            add(String(game.membershipTierLabel))
        return labels
    }
    readonly property var factItems: {
        const game = root.game || ({})
        const items = [{l: qsTr("LAST PLAYED"), v: root.lastPlayedText}]
        if (game.hoursPlayed)
            items.push({l: qsTr("HOURS PLAYED"), v: qsTr("%1 h").arg(game.hoursPlayed)})
        if (game.sessionCount)
            items.push({l: qsTr("SESSIONS"), v: String(game.sessionCount)})
        items.push({l: qsTr("STORES"), v: root.storesText})
        items.push({l: qsTr("AVAILABLE"), v: root.gameAvailable ? qsTr("Yes") : qsTr("No")})
        return items
    }
    readonly property var streamRows: [
        {l: qsTr("Resolution"), v: root.resolutionText},
        {l: qsTr("Frame rate"), v: root.fpsText},
        {l: qsTr("Codec"), v: root.codecText}
    ]

    function scrolled(item) {
        let ancestor = item
        while (ancestor && ancestor !== detailsColumn)
            ancestor = ancestor.parent
        return ancestor !== null
    }
    function revealFocusedControl() {
        if (!root.opened || !root.Window.window)
            return
        const item = root.Window.window.activeFocusItem
        if (!item || !root.scrolled(item))
            return
        const top = item.mapToItem(detailsFlick.contentItem, 0, 0).y
        const margin = DesktopTokens.px(8)
        const maximumY = Math.max(0, detailsFlick.contentHeight - detailsFlick.height)
        // The last control also reveals the read-only summary below it.
        if (!root.scrolled(item.nextItemInFocusChain(true)))
            detailsFlick.contentY = maximumY
        else if (top < detailsFlick.contentY + margin)
            detailsFlick.contentY = Math.max(0, top - margin)
        else if (top + item.height > detailsFlick.contentY + detailsFlick.height - margin)
            detailsFlick.contentY = Math.min(maximumY, top + item.height + margin - detailsFlick.height)
    }
    Connections {
        target: root.Window.window
        function onActiveFocusItemChanged() { Qt.callLater(root.revealFocusedControl) }
    }

    component GameActionItem: MenuItem {
        id: menuItem
        implicitHeight: DesktopTokens.px(36)
        leftPadding: DesktopTokens.px(checkable ? 30 : 12)
        rightPadding: DesktopTokens.px(12)
        hoverEnabled: true
        indicator: DesktopSettingsIcon {
            x: DesktopTokens.px(10)
            anchors.verticalCenter: parent.verticalCenter
            width: DesktopTokens.px(13)
            height: width
            visible: menuItem.checkable && menuItem.checked
            glyph: "check"
            ink: DesktopTokens.focus
        }
        background: Rectangle {
            radius: DesktopTokens.px(7)
            color: menuItem.highlighted || menuItem.hovered ? DesktopTokens.raisedStrong : "transparent"
        }
        contentItem: Text {
            text: menuItem.text
            font.family: DesktopTokens.bodyFont
            font.pixelSize: DesktopTokens.captionSize
            color: DesktopTokens.text
            elide: Text.ElideRight
            verticalAlignment: Text.AlignVCenter
        }
    }

    component GameActionMenu: Menu {
        width: DesktopTokens.px(216)
        x: parent ? parent.width - width : 0
        y: parent ? parent.height + DesktopTokens.px(6) : 0
        padding: DesktopTokens.px(5)
        margins: DesktopTokens.px(8)
        popupType: Popup.Item
        background: Rectangle {
            radius: DesktopTokens.px(12)
            color: DesktopTokens.panel
            border.color: DesktopTokens.seam
        }
    }

    // Swaps the dialog's contents between the game details and this game's stream settings.
    function showStreamSettings(open) {
        if (root.streamSettingsOpen === Boolean(open))
            return
        root.streamSettingsOpen = open
        detailsFlick.contentY = 0
        if (open)
            gameStreamSettings.item.focusBack()
        else
            detailToggles.settingsButton.forceActiveFocus()
    }
    readonly property var summaryCards: [
        {glyph:"monitor", title:resolutionText + " · " + fpsText, detail:customStreamSettings ? qsTr("Custom for this game")
            : codecText + " · " + String(streamSettings.colorQuality || "8bit_420").replace("_", " ")},
        {glyph:"globe", title:regionLabel(), detail:qsTr("Region selected at launch")},
        {glyph:"clock", title:membershipText || qsTr("Membership"), detail:ShellStore.remainingPlaytimeHours !== null
            ? qsTr("%1 h remaining").arg(ShellStore.remainingPlaytimeHours.toFixed(1)) : qsTr("Entitlements checked at launch")}
    ]
    function regionLabel() {
        const value = String(streamSettings.region || "")
        const regions = ShellStore.regions || []
        for (const region of regions)
            if (region.url === value || region.name === value) return String(region.name)
        return value ? qsTr("Selected region") : qsTr("Automatic region")
    }
    Rectangle {
        anchors.fill: parent; color: "#C7040D10"; opacity: reveal.progress
        MouseArea {
            anchors.fill: parent; acceptedButtons: Qt.AllButtons
            hoverEnabled: true; preventStealing: true
            onClicked: root.closeRequested()
            onWheel: wheel => wheel.accepted = true
        }
    }
    Rectangle {
        id: dialog
        objectName: "gameDetailsDialog"
        opacity: reveal.progress
        scale: reveal.zoom
        transformOrigin: Item.Center
        anchors.centerIn: parent
        width: root.dialogWidth; height: root.dialogHeight
        radius: DesktopTokens.px(24); color: Theme.shell; border.width: 1; border.color: Theme.seam
        // Swallow blank-space clicks inside the modal, never activate its scrim.
        MouseArea { anchors.fill: parent; acceptedButtons: Qt.AllButtons; onWheel: wheel => wheel.accepted = true }
        Flickable {
            id: detailsFlick
            objectName: "gameDetailsScroll"
            anchors.fill: parent
            contentWidth: width; contentHeight: detailsColumn.implicitHeight
            clip: true; boundsBehavior: Flickable.StopAtBounds
            flickableDirection: Flickable.VerticalFlick
            onHeightChanged: Qt.callLater(root.revealFocusedControl)
            onContentHeightChanged: Qt.callLater(root.revealFocusedControl)
            ScrollBar.vertical: ScrollBar {
                policy: detailsFlick.contentHeight > detailsFlick.height ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
            }
            Column {
                id: detailsColumn
                width: parent.width
                // The details face; the stream settings face below replaces it in place.
                Item {
                    objectName: "gameDetailsHero"
                    width: parent.width
                    visible: !root.streamSettingsOpen
                    height: Math.max(headerInfo.implicitHeight + DesktopTokens.px(48),
                        Math.min(DesktopTokens.px(280), root.maximumDialogHeight * 0.38))
                    RoundedArtwork {
                        anchors.fill: parent; artwork: DesktopTokens.artworkUrl(root.game, true)
                        fallbackArtwork: DesktopTokens.heroFallbackUrl(root.game, artwork)
                        cornerRadius: DesktopTokens.px(24); scrimStart: 0.1; fallbackColor: Theme.shell
                    }
                    Rectangle {
                        anchors.fill: parent
                        gradient: Gradient {
                            GradientStop { position: 0.25; color: "transparent" }
                            GradientStop { position: 1; color: Theme.shell }
                        }
                    }
                    Column {
                        id: headerInfo
                        x: DesktopTokens.px(24); anchors.bottom: parent.bottom; anchors.bottomMargin: DesktopTokens.px(24)
                        width: parent.width - DesktopTokens.px(48); spacing: DesktopTokens.px(8)
                        Text {
                            objectName: "gameDetailsTitle"
                            width: parent.width; text: root.game ? String(root.game.title || qsTr("Game")) : qsTr("Game")
                            textFormat: Text.PlainText
                            color: Theme.label; font.family: Theme.displayFont
                            font.pixelSize: DesktopTokens.px(34); font.weight: Font.Black
                            wrapMode: Text.WordWrap; maximumLineCount: 2; elide: Text.ElideRight
                        }
                        Text {
                            objectName: "gameDetailsPublisher"
                            width: parent.width
                            textFormat: Text.PlainText
                            wrapMode: Text.WordWrap
                            maximumLineCount: 2
                            elide: Text.ElideRight
                            text: [root.game && (root.game.publisherName || root.game.publisher) || "",
                                root.lastPlayedText, root.game && root.game.hoursPlayed
                                    ? qsTr("%1 h").arg(root.game.hoursPlayed) : ""].filter(Boolean).join(" · ")
                            color: Theme.textMuted
                            font.family: Theme.bodyFont
                            font.pixelSize: DesktopTokens.captionSize
                        }
                    }
                }
                Item {
                    width: parent.width
                    height: bodyContent.implicitHeight + DesktopTokens.px(24)
                    visible: !root.streamSettingsOpen
                    Column {
                        id: bodyContent
                        objectName: "gameDetailsBody"
                        x: DesktopTokens.px(24)
                        width: parent.width - DesktopTokens.px(48)
                        spacing: DesktopTokens.px(20)
                        Column {
                            objectName: "gameDetailsReadiness"
                            width: parent.width
                            spacing: DesktopTokens.px(8)
                            Row {
                                id: membershipNotice
                                objectName: "gameDetailsMembershipNotice"
                                width: parent.width
                                visible: root.lockedByMembership
                                spacing: DesktopTokens.px(8)
                                Image {
                                    y: DesktopTokens.px(2)
                                    width: DesktopTokens.px(14)
                                    height: width
                                    source: "qrc:/qt/qml/OpenNOW/res/icons/desktop-lock.svg"
                                    sourceSize: Qt.size(width * Screen.devicePixelRatio, height * Screen.devicePixelRatio)
                                }
                                Text {
                                    width: parent.width - DesktopTokens.px(22)
                                    text: qsTr("%1 needs a paid GeForce NOW membership. Your Free plan can't start it.")
                                        .arg(String(root.game && root.game.title || qsTr("This game")))
                                    wrapMode: Text.WordWrap
                                    color: Theme.lightMode ? Theme.label : DesktopTokens.amber
                                    font.family: Theme.bodyFont
                                    font.pixelSize: DesktopTokens.captionSize
                                    font.weight: Font.Bold
                                }
                            }
                            Text {
                                id: readinessNoticeLabel
                                objectName: "catalogReadinessNotice"
                                width: parent.width
                                text: I18n.source(ShellStore.cloudMutationMessage || ShellStore.selectedLaunchDecision.message || ShellStore.readinessNotice(root.game), I18n.revision)
                                readonly property bool shown: text !== "" && !(root.lockedByMembership && !ShellStore.cloudMutationMessage
                                    && ShellStore.selectedLaunchDecision.status === "subscription_required")
                                visible: shown
                                wrapMode: Text.WordWrap
                                color: ShellStore.cloudMutationState === "unconfirmed" ? (Theme.lightMode ? Qt.darker(DesktopTokens.danger, 2) : DesktopTokens.danger) : Theme.textMuted
                                font.family: Theme.bodyFont
                                font.pixelSize: DesktopTokens.captionSize
                            }
                            visible: storeVariants.count > 1 || readinessNoticeLabel.shown || root.lockedByMembership
                            Text {
                                text: qsTr("PLATFORM")
                                visible: storeVariants.count > 1
                                color: Theme.textMuted
                                font.family: Theme.bodyFont
                                font.pixelSize: DesktopTokens.smallSize
                                font.weight: Font.Bold
                            }
                            Flow {
                                visible: storeVariants.count > 1
                                width: parent.width
                                spacing: DesktopTokens.px(8)
                                Repeater {
                                    id: storeVariants
                                    model: root.game ? root.game.variants || [] : []
                                    DesktopButton {
                                        id: platformButton
                                        required property var modelData
                                        required property int index
                                        objectName: "desktopStoreVariant" + index
                                        text: String(modelData.store || qsTr("Unknown"))
                                        height: DesktopTokens.px(36)
                                        leftPadding: DesktopTokens.px(14)
                                        rightPadding: DesktopTokens.px(14)
                                        font.pixelSize: DesktopTokens.captionSize
                                        implicitWidth: platformContents.implicitWidth + leftPadding + rightPadding
                                        checkable: true
                                        autoExclusive: true
                                        checked: root.game ? index === Number(root.game.selectedVariantIndex || 0) : false
                                        primary: checked
                                        readonly property string ownership: ConsoleStores.ownership(modelData)
                                        Accessible.description: ConsoleStores.ownershipLabel(modelData)
                                        onClicked: root.variantSelected(index)
                                        Keys.onReturnPressed: root.variantSelected(index)
                                        Keys.onEnterPressed: root.variantSelected(index)
                                        contentItem: Row {
                                            id: platformContents
                                            spacing: DesktopTokens.px(8)
                                            Rectangle {
                                                anchors.verticalCenter: parent.verticalCenter
                                                width: DesktopTokens.px(26)
                                                height: width
                                                radius: DesktopTokens.px(5)
                                                visible: platformLogo.source.toString() !== ""
                                                color: platformButton.checked || Theme.lightMode ? "#202634" : "transparent"
                                                Image {
                                                    id: platformLogo
                                                    objectName: "desktopStoreLogo" + platformButton.index
                                                    anchors.centerIn: parent
                                                    width: DesktopTokens.px(20)
                                                    height: width
                                                    source: DesktopTokens.storeIconUrl(platformButton.modelData.store)
                                                    sourceSize: Qt.size(width * Screen.devicePixelRatio, height * Screen.devicePixelRatio)
                                                    fillMode: Image.PreserveAspectFit
                                                }
                                            }
                                            Text {
                                                anchors.verticalCenter: parent.verticalCenter
                                                text: platformButton.text
                                                font: platformButton.font
                                                color: platformButton.checked ? "#0A0D14" : Theme.label
                                            }
                                            Rectangle {
                                                objectName: "desktopStoreOwnership" + platformButton.index
                                                anchors.verticalCenter: parent.verticalCenter
                                                visible: platformButton.ownership !== "unknown"
                                                width: ownershipTag.implicitWidth + DesktopTokens.px(platformButton.ownership === "owned" ? 22 : 14)
                                                height: DesktopTokens.px(18)
                                                radius: height / 2
                                                color: platformButton.ownership === "owned" ? Qt.rgba(0.114, 0.725, 0.329, 0.16) : "transparent"
                                                border.width: 1
                                                border.color: platformButton.ownership === "owned" ? Qt.rgba(0.114, 0.725, 0.329, 0.45)
                                                    : platformButton.checked ? "#330A0D14" : Theme.seam
                                                Rectangle {
                                                    visible: platformButton.ownership === "owned"
                                                    x: DesktopTokens.px(7)
                                                    anchors.verticalCenter: parent.verticalCenter
                                                    width: DesktopTokens.px(5)
                                                    height: width
                                                    radius: width / 2
                                                    color: DesktopTokens.green
                                                }
                                                Text {
                                                    id: ownershipTag
                                                    x: platformButton.ownership === "owned" ? DesktopTokens.px(15) : DesktopTokens.px(7)
                                                    anchors.verticalCenter: parent.verticalCenter
                                                    text: platformButton.ownership === "owned" ? qsTr("OWNED") : qsTr("NOT OWNED")
                                                    color: platformButton.ownership === "owned"
                                                        ? (platformButton.checked || Theme.lightMode ? "#126B4E" : DesktopTokens.green)
                                                        : platformButton.checked ? "#990A0D14" : Theme.textMuted
                                                    font.family: Theme.monoFont
                                                    font.pixelSize: DesktopTokens.tinySize
                                                    font.weight: Font.Bold
                                                    font.letterSpacing: 0.6
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        RowLayout {
                            id: actionRow
                            objectName: "gameDetailsPrimaryActions"
                            width: parent.width
                            spacing: DesktopTokens.px(10)
                            DesktopButton {
                                id: primaryAction
                                objectName: "desktopGamePlay"
                                Layout.fillWidth: true; Layout.minimumWidth: 0; Layout.preferredHeight: DesktopTokens.px(52)
                                font.pixelSize: DesktopTokens.captionSize
                                leftPadding: DesktopTokens.px(14); rightPadding: DesktopTokens.px(14)
                                primary: true; glyph: "desktop-play.svg"; text: ShellStore.selectedGameActionLabel()
                                enabled: root.game !== null && !ShellStore.cloudMutationBusy && ShellStore.launchInspectRequestId === ""
                                onClicked: root.playRequested()
                            }
                            DesktopGameDetailToggles {
                                id: detailToggles
                                objectName: "gameDetailsToggles"
                                game: root.game
                                favoriteButton.objectName: "gameDetailsFavorite"
                                settingsButton.objectName: "gameDetailsStreamSettings"
                                onSettingsToggled: root.showStreamSettings(!root.streamSettingsOpen)
                            }
                            DesktopButton {
                                Layout.preferredWidth: DesktopTokens.px(52); Layout.preferredHeight: DesktopTokens.px(52)
                                themedGlyph: "folder"; leftPadding: 0; rightPadding: 0
                                Accessible.name: qsTr("Collections")
                                ToolTip.visible: hovered; ToolTip.text: Accessible.name
                                onClicked: collectionMenu.open()
                                GameActionMenu {
                                    id: collectionMenu
                                    GameActionItem { text: qsTr("Pin to Home"); checkable: true; checked: root.game && ShellStore.isFavorite(root.game); onTriggered: if (root.game) ShellStore.toggleFavorite(root.game) }
                                }
                            }
                            DesktopButton {
                                Layout.preferredWidth: DesktopTokens.px(52); Layout.preferredHeight: DesktopTokens.px(52)
                                themedGlyph: "more"; leftPadding: 0; rightPadding: 0
                                Accessible.name: qsTr("More game actions")
                                onClicked: moreMenu.open()
                                GameActionMenu {
                                    id: moreMenu
                                    GameActionItem { text: qsTr("Close details"); onTriggered: root.closeRequested() }
                                }
                            }
                        }
                        CloudLibraryActions {
                            width: parent.width
                            game: root.game
                            showFavorites: false
                            showStatus: false
                        }
                        GridLayout {
                            id: summaryGrid
                            objectName: "gameDetailsSummary"
                            width: parent.width
                            columns: width < DesktopTokens.px(620) ? 2 : 3
                            uniformCellWidths: true
                            columnSpacing: DesktopTokens.px(10); rowSpacing: DesktopTokens.px(10)
                            Repeater {
                                model: root.summaryCards
                                delegate: Rectangle {
                                    required property var modelData
                                    required property int index
                                    objectName: "gameDetailsSummaryCard"
                                    // Two columns: the last card takes a full row rather than leave a hole.
                                    Layout.columnSpan: summaryGrid.columns === 2 && index === 2 ? 2 : 1
                                    Layout.fillWidth: true; Layout.minimumWidth: 0; Layout.preferredHeight: DesktopTokens.px(68)
                                    Layout.preferredWidth: DesktopTokens.px(180)
                                    radius: DesktopTokens.px(16); color: DesktopTokens.raised
                                    RowLayout {
                                        anchors.fill: parent; anchors.margins: DesktopTokens.px(12); spacing: DesktopTokens.px(12)
                                        Rectangle {
                                            Layout.preferredWidth: DesktopTokens.px(36); Layout.preferredHeight: DesktopTokens.px(36)
                                            radius: DesktopTokens.px(11); color: DesktopTokens.raised
                                            // Paper's accent icons sit on their own tile. Never use
                                            // the fixed dark-ink settings SVGs on a dark surface.
                                            DesktopSettingsIcon {
                                                anchors.centerIn: parent; width: DesktopTokens.px(18); height: DesktopTokens.px(18)
                                                glyph: modelData.glyph
                                                ink: Theme.lightMode ? Theme.label : Theme.focus
                                            }
                                        }
                                        ColumnLayout {
                                            Layout.fillWidth: true; Layout.minimumWidth: 0; spacing: DesktopTokens.px(2)
                                            Text { Layout.fillWidth: true; Layout.minimumWidth: 0; text: modelData.title; elide: Text.ElideRight; color: Theme.label; font.family: Theme.bodyFont; font.pixelSize: DesktopTokens.captionSize; font.weight: Font.Bold }
                                            Text { Layout.fillWidth: true; Layout.minimumWidth: 0; text: modelData.detail; elide: Text.ElideRight; color: Theme.textMuted; font.family: Theme.bodyFont; font.pixelSize: DesktopTokens.smallSize }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // Loaded by URL so the details face carries none of the stream settings' bindings.
                Loader {
                    id: gameStreamSettings
                    width: parent.width
                    active: root.streamSettingsOpen
                    visible: active
                    source: "DesktopGameStreamSettings.qml"
                    // Return must not reach the modal, where it starts the game. The guard
                    // sits on the Loader so it still applies when focus falls back to it.
                    Keys.onReturnPressed: event => event.accepted = true
                    Keys.onEnterPressed: event => event.accepted = true
                    onLoaded: {
                        item.game = Qt.binding(() => root.game)
                        item.playText = Qt.binding(() => primaryAction.text)
                        item.playEnabled = Qt.binding(() => primaryAction.enabled)
                        item.backRequested.connect(() => root.showStreamSettings(false))
                        item.playRequested.connect(() => root.playRequested())
                        item.globalSettingsRequested.connect(() => AppController.navigate("settings-streaming"))
                    }
                }
            }
        }
        DesktopButton {
            objectName: "gameDetailsClose"
            anchors.right: parent.right; anchors.rightMargin: -width / 2
            anchors.top: parent.top; anchors.topMargin: -height / 2
            width: DesktopTokens.px(36); height: DesktopTokens.px(36); themedGlyph: "close"; leftPadding: 0; rightPadding: 0
            cornerRadius: width / 2
            Accessible.name: qsTr("Close details")
            onClicked: root.closeRequested()
        }
    }
    Keys.onEscapePressed: root.streamSettingsOpen ? root.showStreamSettings(false) : root.closeRequested()
    Keys.onReturnPressed: if (primaryAction.enabled) root.playRequested()
}
