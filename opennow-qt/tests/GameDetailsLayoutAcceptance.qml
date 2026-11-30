import QtQuick
import QtQuick.Window
import OpenNOW

OwnershipAcceptance {
    id: root
    property var host: null
    property var modal: null
    property var scroll: null
    property var primary: null
    property var controls: []
    property int controlIndex: 0
    property int phase: 0
    property int key: 0
    property bool settling: false
    onKeyChanged: if (key !== 0) settling = true
    property int modifiers: 0
    readonly property bool owned: Qt.application.arguments.indexOf("--details-owned") >= 0
    readonly property bool reportFocusCheck: Qt.application.arguments.indexOf("--details-session-report") >= 0
    property int playCount: 0
    property Connections playObserver: Connections {
        target: root.reportFocusCheck ? root.modal : null
        function onPlayRequested() { root.playCount++ }
    }

    function inside(item, bounds) {
        const top = item.mapToItem(bounds, 0, 0)
        const edge = item.mapToItem(bounds, item.width, item.height)
        check(top.x >= -1 && top.y >= -1 && edge.x <= bounds.width + 1 && edge.y <= bounds.height + 1,
            item.objectName + " exceeds its bounds: " + [top.x, top.y, edge.x, edge.y, bounds.width, bounds.height])
    }
    function buttons(item) {
        let found = []
        for (const child of item.children || []) {
            if (!child.visible || !child.enabled) continue
            if (child.activeFocusOnTab && typeof child.clicked === "function") found.push(child)
            else found = found.concat(buttons(child))
        }
        return found
    }
    function contained(item) {
        for (const child of item.children || []) {
            if (!child.visible) continue
            inside(child, item)
            contained(child)
        }
    }
    function polishLayout(item) {
        item.ensurePolished()
        for (const child of item.children || []) polishLayout(child)
        item.ensurePolished()
    }
    function unobscured(control) {
        const close = find(modal, "gameDetailsClose")
        const top = control.mapToItem(modal, 0, 0)
        const corner = close.mapToItem(modal, 0, 0)
        check(top.x + control.width <= corner.x || top.x >= corner.x + close.width
            || top.y + control.height <= corner.y || top.y >= corner.y + close.height,
            "close button covers " + control.objectName)
    }
    function verifyHomePlay(selected) {
        const poster = find(host, "desktopHomePoster-" + selected.id)
        check(poster, "Home rail poster was not created")
        AppController.inputMode = "keyboard"
        poster.current = true
        const play = find(poster, "desktopPosterPlay")
        check(play && play.visible, "Home poster Play button is not visible on the selected card")
        poster.activateAt(play.mapToItem(poster, play.width / 2, play.height / 2))
        const inspection = request(ShellStore.launchInspectRequestId)
        check(AppController.route === "home" && inspection && inspection.method === "catalog.launch.inspect"
            && inspection.params.appId === selected.id && inspection.params.variantId === selected.variants[0].id,
            "Home Play opened details instead of launching the selected store version")
        ShellStore.invalidateLaunchInspection()
        ShellStore.pendingLaunchParams = null
        ShellStore.streamState = "idle"
        ShellStore.streamMessage = ""
        poster.activateAt(Qt.point(poster.width / 2, DesktopTokens.px(8)))
        check(AppController.route === "game-detail" && ShellStore.selectedGame.id === selected.id,
            "Home card body no longer opens details")
    }
    function run(windowHost) {
        host = windowHost
        const scaleIndex = Qt.application.arguments.indexOf("--details-scale")
        const scale = scaleIndex >= 0 ? Number(Qt.application.arguments[scaleIndex + 1]) : 1
        ShellStore.settings = Object.assign({}, ShellStore.settings, {onboardingCompleted:true, desktopUiScale:scale,
            resolution:"1920x1080", fps:60, codec:"h264"})
        DesktopTokens.uiScale = scale
        ShellStore.authGeneration = 42
        ShellStore.authSession = {user:{userId:"fixture-user",displayName:"Layout fixture"},provider:{idpId:"fixture-provider",code:"NVIDIA"}}
        ShellStore.nativeRuntimeReady = true
        const owner = ShellStore.catalogOwnerState
        owner.resetCloudActions()
        const selected = game(owned ? 0 : 1)
        selected.title = owned ? "Single-store game" : "A multi-store game with a longer title"
        selected.publisherName = owned ? "Example publisher" : "Example publisher with a longer name"
        selected.dlss = owned ? null : {frameGeneration: 2}
        selected.heroImageUrl = "qrc:/qt/qml/OpenNOW/res/brand/desktop-renew.jpg"
        if (owned) {
            selected.variants = selected.variants.slice(0, 1)
            selected.variants[0].libraryStatus = "PLATFORM_SYNC"
        } else {
            selected.variants.push({id:"789",store:"XBOX",libraryStatus:"NOT_OWNED",librarySelected:false,gfnStatus:"AVAILABLE",playStatus:"UNKNOWN"})
        }
        selected.availableStores = selected.variants.map(variant => variant.store)
        selected.lastPlayed = "2026-09-07T18:49:52Z"
        owner.catalogGames = [selected]
        owner.catalogState = "ready"
        owner.catalogComplete = true
        if (owned && !reportFocusCheck) verifyHomePlay(selected)
        ShellStore.selectedGame = selected
        AppController.navigate("game-detail")
        if (reportFocusCheck) {
            modal = find(host, "desktopGameModal")
            const backend = "VideoToolbox AV1/Metal with a longer backend description"
            ShellStore.lastSessionReport = {gameTitle:selected.title, durationMs:120000,
                mediaBackend:host.Window.window.height === 540 ? (backend + " ").repeat(8) : backend,
                transport:"NVST", decoderErrors:null, outputErrors:null, drops:{audioPacketDropCount:12345678}}
            AppController.showOverlay("session-report")
            return true
        }
        primary = bindDetail(host)
        detail(owned ? "ready" : "ownership_required")
        if (!owned) owner.selectedLaunchDecision = {status:"ownership_required",
            message:"Confirm that you already own this store version before adding it to your GeForce NOW library. This does not buy the game or grant a license."}
        modal = find(host, "desktopGameModal")
        scroll = find(modal, "gameDetailsScroll")
        polishLayout(modal)
        return true
    }
    function advance() {
        if (reportFocusCheck)
            return advanceReportFocus()
        polishLayout(modal)
        if (settling) {
            settling = false
            return 0
        }
        if (phase === 0) {
            const title = find(modal, "gameDetailsTitle")
            const publisher = find(modal, "gameDetailsPublisher")
            check(title && publisher && publisher.text.startsWith(modal.game.publisherName + " · "),
                "the details header does not lead with the publisher")
            check(Math.abs(title.mapToItem(modal, 0, 0).x - publisher.mapToItem(modal, 0, 0).x) <= 1,
                "the publisher and game title do not share a left edge")
            check(!find(modal, "gameDlssChips") && !find(modal, "gameDlssPanel"),
                "the game prompt still shows DLSS comparisons")
            inside(primary, scroll)
            inside(find(modal, "gameDetailsClose"), modal)
            const body = find(modal, "gameDetailsBody")
            const sections = [find(modal, "gameDetailsReadiness"), find(modal, "gameDetailsPrimaryActions"),
                find(modal, "cloudLibraryActions"), find(modal, "gameDetailsSummary")]
            for (let i = 0; i < sections.length; ++i) {
                inside(sections[i], body)
                if (i > 0) check(sections[i].y - sections[i - 1].y - sections[i - 1].height >= DesktopTokens.px(20) - 1,
                    "adjacent sections lost their scaled vertical spacing: " + [i, sections[i].y, sections[i - 1].y, sections[i - 1].height, body.spacing, DesktopTokens.uiScale])
            }
            const summary = sections[3]
            const bottom = summary.mapToItem(scroll.contentItem, 0, summary.height).y
            check(Math.abs(scroll.contentHeight - bottom - DesktopTokens.px(24)) <= 1, "bottom padding is missing from the scroll extent")
            for (const card of summary.children) {
                if (!card.visible || card.width <= 0 || card.height <= 0) continue
                inside(card, summary)
                if (card.objectName === "gameDetailsSummaryCard") contained(card)
            }
            controls = buttons(body)
            check(controls.length >= 7 && controls[controls.length - 1].objectName === "gameDetailsTune", "missing detail controls")
            controls[0].forceActiveFocus()
            phase = 1
            return 0
        }
        if (phase === 1) {
            const control = controls[controlIndex]
            check(control.activeFocus, "Tab did not reach " + control.objectName + " " + control.text)
            inside(control, scroll)
            unobscured(control)
            if (++controlIndex < controls.length) {
                key = Qt.Key_Tab
                return 0
            }
            check(scroll.contentHeight - DesktopTokens.px(24) <= scroll.height || scroll.contentY > 0,
                "keyboard focus did not reveal the footer")
            scroll.contentY = Math.max(0, scroll.contentHeight - scroll.height)
            phase = 2
            return 0
        }
        if (phase === 2) {
            inside(find(modal, "gameDetailsSummary"), scroll)
            if (!owned) {
                find(modal, "desktopStoreVariant0").forceActiveFocus()
                key = Qt.Key_Return
                phase = 3
                return 0
            }
            phase = 4
            primary.forceActiveFocus()
            key = Qt.Key_Return
            return 0
        }
        if (phase === 3) {
            check(ShellStore.selectedGame.selectedVariantIndex === 0, "keyboard selection changed the wrong store")
            ShellStore.selectGameVariant(1)
            detail("ownership_required")
            primary.forceActiveFocus()
            key = Qt.Key_Return
            phase = 4
            return 0
        }
        if (phase === 4) {
            if (owned) {
                check(ShellStore.launchInspectRequestId !== "", "owned action bypassed launch inspection")
                client.requestFailed(ShellStore.launchInspectRequestId, "network_error", "Fixture stops before session allocation")
            } else {
                check(ShellStore.ownershipConfirmation && ShellStore.ownershipConfirmation.variantId === "456",
                    "unowned action did not confirm the selected store version")
                ShellStore.ownershipConfirmation = null
            }
            check(count("session.create") === 0, "layout interactions allocated a session")
            primary.forceActiveFocus()
            key = Qt.Key_Escape
            phase = 5
            return 0
        }
        if (phase === 5) {
            check(!modal.opened, "Escape did not dismiss details")
            AppController.navigate("game-detail")
            detail(owned ? "ready" : "ownership_required")
            polishLayout(modal)
            phase = 6
            return 0
        }
        if (phase === 6) {
            inside(primary, scroll)
            check(primary.activeFocus, "reopening did not restore primary action focus")
            if (Qt.application.arguments.indexOf("--details-bottom") >= 0)
                scroll.contentY = Math.max(0, scroll.contentHeight - scroll.height)
            phase = 7
            return 0
        }
        return 1
    }

    function advanceReportFocus() {
        if (settling) {
            settling = false
            return 0
        }
        const window = host.Window.window
        check(window.active, "the desktop report check requires an active window")
        const loader = find(host, "mainRouteLoader")
        const report = find(host, "desktopSessionReport")
        if (phase === 0 || phase === 2) {
            check(AppController.overlay === "session-report" && report,
                  "the desktop session report is not displayed")
            check(!loader.enabled, "the report left the background route enabled")
            const done = find(report, "sessionReportDoneButton")
            const panel = find(report, "sessionReportPanel")
            const notice = find(report, "sessionReportErrorStatus")
            const reportScroll = find(report, "sessionReportScroll")
            polishLayout(panel)
            check(panel.color.a === 1, "the report panel lets the previous screen show through")
            inside(notice, panel)
            inside(done, panel)
            inside(find(report, "sessionReportDiagnosticsButton"), panel)
            function verifyMetricBounds(item) {
                if (item.objectName === "sessionReportMetricValue") {
                    inside(item, item.parent.parent)
                    check(item.contentWidth <= item.width + 1, "the report metric overflows its column")
                }
                for (const child of item.children || []) verifyMetricBounds(child)
            }
            verifyMetricBounds(reportScroll)
            if (window.height === 540) {
                check(reportScroll.interactive, "the compact report metrics cannot scroll (body "
                    + reportScroll.height + ", content " + reportScroll.contentHeight + ")")
                const footerPosition = notice.mapToItem(panel, 0, 0)
                reportScroll.contentY = reportScroll.contentHeight - reportScroll.height
                check(notice.mapToItem(panel, 0, 0).y === footerPosition.y,
                    "scrolling the metrics moved the error status")
            }
            check(done.activeFocus, "the queued game modal callback stole report focus")
            if (phase === 2)
                find(report, "sessionReportDiagnosticsButton").forceActiveFocus()
            key = Qt.Key_Return
            phase++
            return 0
        }
        if (phase === 1) {
            check(AppController.overlay === "" && AppController.route === "game-detail",
                  "Done did not dismiss only the report")
            check(loader.enabled && playCount === 0,
                  "report Enter reached the background game action")
            check(find(modal, "desktopGamePlay").activeFocus,
                  "closing the report did not restore game modal focus")
            AppController.showOverlay("session-report")
            phase++
            return 0
        }
        check(phase === 3 && AppController.route === "diagnostics" && AppController.overlay === "",
              "the focused report Diagnostics action did not navigate")
        check(playCount === 0 && loader.enabled, "report input leaked to the game modal")
        return 1
    }
}
