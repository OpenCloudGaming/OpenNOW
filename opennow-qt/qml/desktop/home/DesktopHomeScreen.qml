pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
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

    readonly property var games: (ShellStore.catalogGames || []).filter(game => !ShellStore.isHidden(game))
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
    readonly property var favoriteGames: root.games.filter(game => ShellStore.isFavorite(game))
        .slice(0, root.homeTileCount)
    readonly property var libraryGames: {
        const shown = new Set(root.jumpGames.concat(root.favoriteGames).map(game => ShellStore.gameIdentity(game)))
        return root.games.filter(game => !shown.has(ShellStore.gameIdentity(game))).slice(0, root.homeTileCount)
    }
    readonly property var rows: [heroRow, jumpRail, favoriteRail, libraryRail]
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
        const row = root.rows[zone]
        return row && row.games ? row.games : []
    }

    component GameShelf: Column {
        id: rail
        required property int zone
        required property string title
        required property var games
        property bool loading: false
        property string libraryAction: qsTr("See all  ›")
        visible: games.length > 0 || loading
        width: parent.width
        spacing: 8

        Item {
            width: parent.width
            height: Math.max(shelfTitle.implicitHeight, seeAll.implicitHeight)
            Text {
                id: shelfTitle
                width: Math.max(0, seeAll.x - 12)
                anchors.verticalCenter: parent.verticalCenter
                text: rail.title
                elide: Text.ElideRight
                color: DesktopTokens.text
                font.family: Theme.displayFont
                font.pixelSize: DesktopTokens.headingSize
                font.weight: Font.Black
            }
            Text {
                id: seeAll
                x: parent.width - width
                anchors.verticalCenter: parent.verticalCenter
                text: rail.libraryAction
                color: seeAllHover.hovered ? DesktopTokens.text : DesktopTokens.textMuted
                font.family: Theme.bodyFont
                font.pixelSize: DesktopTokens.smallSize
                font.weight: Font.Bold
                Accessible.role: Accessible.Link
                Accessible.onPressAction: root.routeRequested("library")
                HoverHandler { id: seeAllHover; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: root.routeRequested("library") }
            }
        }

        Row {
            width: parent.width
            spacing: root.railGap

            Repeater {
                model: rail.loading ? root.homeTileCount : rail.games.length
                Loader {
                    id: slot
                    required property int index
                    readonly property var game: rail.games[index] || null
                    visible: game !== null || rail.loading
                    z: item ? item.z : 0
                    width: root.homeTileWidth
                    height: root.homeTileHeight
                    sourceComponent: game ? poster : rail.loading ? skeleton : null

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
    }

    function setSelection(zone, index) {
        root.focusZone = Math.max(0, Math.min(root.rows.length - 1, zone))
        const count = root.focusZone === 0 ? (heroRow.visible ? 2 : 0) : root.zoneGames(root.focusZone).length
        root.focusIndex = Math.max(0, Math.min(Math.max(0, count - 1), index))
        root.ensureSelectionVisible()
    }

    function ensureSelectionVisible() {
        const row = root.rows[root.focusZone]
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
        while (nextZone >= 0 && nextZone < root.rows.length
                && !(nextZone === 0 ? heroRow.visible : root.zoneGames(nextZone).length))
            nextZone += delta
        if (nextZone < 0 || nextZone >= root.rows.length)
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
        ScrollBar.vertical: ScrollBar {}

        Column {
            id: homeColumn
            x: 24
            y: 18
            width: contentFlick.width - 48
            spacing: 24

            DesktopGameCarousel {
                id: heroRow
                objectName: "desktopHomeNewGames"
                visible: slides.length > 0
                width: parent.width
                slides: root.heroSlides
                gameLabel: qsTr("New on GeForce NOW")
                autoAdvance: root.active && !contentFlick.moving
                    && contentFlick.contentY < y + homeColumn.y + height
                selectedAction: root.focusZone === 0 && AppController.inputMode !== "pointer" ? root.focusIndex : -1
                onPlayRequested: game => root.playRequested(game)
                onDetailsRequested: game => root.openGame(game)
            }

            GameShelf {
                id: jumpRail
                objectName: "desktopHomeRecent"
                zone: 1
                title: qsTr("Jump back in")
                games: root.jumpGames
                libraryAction: qsTr("See all %1  ›").arg(root.games.length)
            }

            GameShelf {
                id: favoriteRail
                objectName: "desktopHomeFavorites"
                zone: 2
                title: qsTr("Favourites")
                games: root.favoriteGames
            }

            GameShelf {
                id: libraryRail
                objectName: "desktopHomeLibrary"
                zone: 3
                title: qsTr("Your library")
                games: root.libraryGames
                loading: root.catalogLoading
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
