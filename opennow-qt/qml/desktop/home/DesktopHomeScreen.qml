pragma ComponentBehavior: Bound

import QtQuick
import OpenNOW

FocusScope {
    id: root
    objectName: "desktopHomeScreen"

    readonly property string pageTitle: qsTr("Home")
    readonly property string pageSubtitle: ShellStore.catalogTotalCount
        ? qsTr("%1 games").arg(ShellStore.catalogTotalCount)
        : qsTr("Your library")
    property int focusZone: 0
    property int focusIndex: 0
    property bool active: true

    signal routeRequested(string route)
    signal gameRequested(var game)
    signal playRequested(var game)

    anchors.fill: parent
    focus: active
    clip: true
    Accessible.role: Accessible.Pane
    Accessible.name: pageTitle

    readonly property var games: ShellStore.catalogGames || []
    readonly property bool catalogLoading: ShellStore.catalogInitialLoading
    readonly property var heroSlides: ShellStore.newlyAddedGames.map(game => ({
        kind: "game",
        title: String(game.title || ""),
        body: String(game.publisherName || ""),
        image: DesktopTokens.artworkUrl(game, true),
        game: game
    }))
    readonly property var jumpGames: root.games.filter(game => Boolean(game.lastPlayed))
        .sort((left, right) => String(right.lastPlayed).localeCompare(String(left.lastPlayed)))
        .slice(0, root.homeTileCount)
    readonly property var favoriteGames: {
        const list = []
        for (let i = 0; i < root.games.length; ++i) {
            if (ShellStore.isFavorite(root.games[i]))
                list.push(root.games[i])
        }
        return list
    }
    readonly property int railGap: 14
    readonly property int railInnerWidth: Math.max(200, contentFlick.width - 48)
    readonly property int homeTileCount: {
        const fit = Math.max(1, Math.floor((root.railInnerWidth + root.railGap) / (112 + root.railGap)))
        return Math.max(1, Math.min(fit, 10))
    }
    onHomeTileCountChanged: root.focusIndex = Math.min(root.focusIndex,
        root.focusZone === 0 ? 1 : Math.max(0, Math.min(root.homeTileCount, root.zoneGames(root.focusZone).length) - 1))
    readonly property int homeTileWidth: Math.max(112, Math.floor((root.railInnerWidth - root.railGap * (root.homeTileCount - 1)) / root.homeTileCount))
    readonly property int homeTileHeight: Math.round(root.homeTileWidth * 168 / 112)

    function zoneGames(zone) {
        return zone === 1 ? root.jumpGames : root.favoriteGames.slice(0, root.homeTileCount)
    }

    component HomePosters: Row {
        id: rail
        required property int zone
        readonly property var games: root.zoneGames(zone)
        y: 30
        width: parent.width
        spacing: root.railGap

        Repeater {
            model: root.homeTileCount
            Loader {
                id: slot
                required property int index
                readonly property var game: rail.games[index] || null
                visible: game !== null || root.catalogLoading
                z: item ? item.z : 0
                width: root.homeTileWidth
                height: root.homeTileHeight
                sourceComponent: game ? poster : root.catalogLoading ? skeleton : null

                Component {
                    id: skeleton
                    DesktopPosterSkeleton {}
                }
                Component {
                    id: poster
                    DesktopHomePoster {
                        game: slot.game
                        tileWidth: root.homeTileWidth
                        tileHeight: root.homeTileHeight
                        current: root.focusZone === rail.zone && root.focusIndex === slot.index
                        onActivated: root.openGame(slot.game)
                        onPlayRequested: root.playRequested(slot.game)
                    }
                }
            }
        }
    }

    function setSelection(zone, index) {
        root.focusZone = Math.max(0, Math.min(2, zone))
        const count = root.focusZone === 0 ? (heroRow.visible ? 2 : 0) : root.zoneGames(root.focusZone).length
        root.focusIndex = Math.max(0, Math.min(Math.max(0, count - 1), index))
        root.ensureSelectionVisible()
    }

    function ensureSelectionVisible() {
        const row = root.focusZone === 0 ? heroRow : root.focusZone === 1 ? jumpRail : playingRail
        const top = row.y + homeColumn.y
        const bottom = top + row.height
        const maximum = Math.max(0, contentFlick.contentHeight - contentFlick.height)
        if (top < contentFlick.contentY)
            contentFlick.contentY = Math.min(maximum, top)
        else if (bottom > contentFlick.contentY + contentFlick.height)
            contentFlick.contentY = Math.min(maximum, Math.max(0, bottom - contentFlick.height + 12))
    }

    function moveHorizontal(delta) {
        const count = root.focusZone === 0 ? (heroRow.visible ? 2 : 0) : root.zoneGames(root.focusZone).length
        if (count <= 0)
            return
        root.setSelection(root.focusZone, Math.max(0, Math.min(count - 1, root.focusIndex + delta)))
    }

    function moveVertical(delta) {
        let nextZone = root.focusZone + delta
        while (nextZone >= 0 && nextZone <= 2
                && !(nextZone === 0 ? heroRow.visible : root.zoneGames(nextZone).length))
            nextZone += delta
        if (nextZone < 0 || nextZone > 2)
            return
        let nextIndex = root.focusIndex
        if (nextZone === 0)
            nextIndex = Math.min(1, Math.round(root.focusIndex / 4))
        else if (root.focusZone === 0)
            nextIndex = Math.min(8, root.focusIndex * 2)
        root.setSelection(nextZone, nextIndex)
    }

    function openGame(game) {
        if (!game)
            return
        root.gameRequested(game)
    }

    function activateSelection() {
        if (root.focusZone === 0) {
            if (heroRow.slideGame && root.focusIndex === 0)
                root.playRequested(heroRow.slideGame)
            else if (root.focusIndex === 1)
                root.openGame(heroRow.slideGame)
            return
        }
        const selectedGames = root.zoneGames(root.focusZone)
        if (selectedGames.length > root.focusIndex)
            root.openGame(selectedGames[root.focusIndex])
    }

    Keys.onPressed: event => {
        if (event.key === Qt.Key_Left) {
            root.moveHorizontal(-1)
        } else if (event.key === Qt.Key_Right) {
            root.moveHorizontal(1)
        } else if (event.key === Qt.Key_Up) {
            root.moveVertical(-1)
        } else if (event.key === Qt.Key_Down) {
            root.moveVertical(1)
        } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space) {
            root.activateSelection()
        } else {
            return
        }
        event.accepted = true
    }

    Flickable {
        id: contentFlick
        anchors.fill: parent
        contentWidth: width
        contentHeight: Math.max(height, homeColumn.implicitHeight + 28)
        clip: true
        interactive: true
        boundsBehavior: Flickable.StopAtBounds
        flickDeceleration: 5200
        maximumFlickVelocity: 2200
        Accessible.role: Accessible.Pane

        Column {
            id: homeColumn
            x: 24
            y: 18
            width: contentFlick.width - 48
            spacing: 18

            DesktopGameCarousel {
                id: heroRow
                objectName: "desktopHomeNewGames"
                visible: slides.length > 0
                width: parent.width
                slides: root.heroSlides
                gameLabel: qsTr("New on GeForce NOW")
                autoAdvance: root.active
                selectedAction: root.focusZone === 0 && AppController.inputMode !== "pointer" ? root.focusIndex : -1
                onPlayRequested: game => root.playRequested(game)
                onDetailsRequested: game => root.openGame(game)
            }

            Item {
                id: jumpRail
                visible: root.jumpGames.length > 0 || root.catalogLoading
                width: parent.width
                height: 30 + root.homeTileHeight
                Text { text: qsTr("Jump back in"); color: DesktopTokens.text; font.family: Theme.displayFont; font.pixelSize: 16; font.weight: Font.Black; font.letterSpacing: -0.2 }
                Text {
                    id: seeJumpLabel
                    anchors.right: parent.right; y: 1
                    text: root.games.length > 0 ? qsTr("See all %1  ›").arg(root.games.length) : qsTr("See all  ›")
                    color: seeJump.hovered ? DesktopTokens.text : DesktopTokens.textMuted
                    font.family: Theme.bodyFont; font.pixelSize: 11; font.weight: Font.Bold
                    HoverHandler { id: seeJump; cursorShape: Qt.PointingHandCursor }
                    TapHandler { onTapped: root.routeRequested("library") }
                }
                HomePosters { zone: 1 }
            }

            Item {
                id: playingRail
                visible: root.favoriteGames.length > 0 || root.catalogLoading
                width: parent.width
                height: 30 + root.homeTileHeight
                Text { text: qsTr("Favourites"); color: DesktopTokens.text; font.family: Theme.displayFont; font.pixelSize: 16; font.weight: Font.Black; font.letterSpacing: -0.2 }
                Text {
                    anchors.right: parent.right; y: 1
                    text: qsTr("See all  ›")
                    color: seeFavorites.hovered ? DesktopTokens.text : DesktopTokens.textMuted
                    font.family: Theme.bodyFont; font.pixelSize: 11; font.weight: Font.Bold
                    HoverHandler { id: seeFavorites; cursorShape: Qt.PointingHandCursor }
                    TapHandler { onTapped: root.routeRequested("library") }
                }
                HomePosters { zone: 2 }
            }
        }
    }

    function loadNewlyAdded() {
        if (active)
            ShellStore.ensureNewlyAdded()
    }

    onActiveChanged: loadNewlyAdded()
    Connections {
        target: ShellStore
        function onReadyChanged() { root.loadNewlyAdded() }
        function onStoreSessionReset() { root.loadNewlyAdded() }
    }

    Component.onCompleted: {
        root.loadNewlyAdded()
        root.focusZone = 0
        root.focusIndex = Math.max(0, Math.min(1, ShellStore.focusIndex("desktop-home")))
        if (root.active)
            Qt.callLater(root.forceActiveFocus)
    }
    onFocusIndexChanged: ShellStore.rememberFocus("desktop-home", focusIndex)
}
