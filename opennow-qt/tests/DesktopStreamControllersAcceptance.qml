import QtQuick
import OpenNOW

QtObject {
    id: fixture
    property int key: 0
    property int modifiers: 0
    property int step: 0
    property Item parent: null
    property Item video: null
    property string sessionId: "stream-controllers-fixture"

    readonly property var xboxOne: ({instanceId: 11, slot: 1, name: "Xbox Wireless Controller", family: "xbox",
        powerState: "onBattery", batteryPercent: 72, charging: false,
        profileKey: "guid:030000005e040000130b000001050000", hasSerial: false})
    readonly property var dualSense: ({instanceId: 12, slot: 2, name: "DualSense Wireless Controller", family: "playstation",
        powerState: "charging", batteryPercent: 40, charging: true,
        profileKey: "serial:054c:0ce6:a1b2c3d4e5f6", hasSerial: true})
    readonly property var xboxTwin: ({instanceId: 13, slot: 3, name: "Xbox Wireless Controller", family: "xbox",
        powerState: "onBattery", batteryPercent: 41, charging: false,
        profileKey: "guid:030000005e040000130b000001050000", hasSerial: false})
    readonly property var genericPad: ({instanceId: 14, slot: 4, name: "8BitDo Pro 2", family: "generic",
        powerState: "noBattery", batteryPercent: -1, charging: false,
        profileKey: "guid:03000000c82d00000660000000010000", hasSerial: false})
    readonly property var steamPad: ({instanceId: 15, slot: 2, name: "Steam Controller", family: "generic",
        powerState: "onBattery", batteryPercent: 64, charging: false,
        profileKey: "serial:28de:1205:steamfixture01", hasSerial: true,
        extraButtons: ["paddle1", "paddle2", "paddle3", "paddle4", "misc1", "touchpad", "misc2", "misc3", "misc4", "misc5", "misc6"],
        hasGyro: true, touchpads: 2, steamLayout: true})

    property QtObject settingsClient: QtObject {
        property int serial: 0
        function request(method, params, timeout) {
            return method === "settings.set" ? "stream-controllers-setting-" + (++serial) : ""
        }
        function cancel(id) {}
    }

    property QtObject input: QtObject {
        property var flightDevices: []
        property var supportedFlightDevices: []
        property bool forwardFlightControls: true
        property var basePads: []
        property var controllerProfiles: ({})
        property bool swapControllerAB: false
        property int leftStickDeadzone: 5
        property int rightStickDeadzone: 5
        property int vibrationIntensity: 100
        property var steamMenus: []
        property var steamInputTuning: ({})
        property string gameTitle: ""
        readonly property string gameLayoutKey: gameTitle.trim().toLowerCase()
        signal steamActionSetChanged(string title)
        signal streamShortcutRequested(string action)
        function tuned(pad) {
            const profile = controllerProfiles[pad.profileKey] || {}
            const games = profile.gameLayouts || {}
            const forGame = gameLayoutKey !== "" && typeof games[gameLayoutKey] === "string"
            const tunedPad = Object.assign({}, pad, {
                leftStickDeadzone: profile.leftStickDeadzone ?? leftStickDeadzone,
                rightStickDeadzone: profile.rightStickDeadzone ?? rightStickDeadzone,
                vibrationIntensity: profile.vibrationIntensity ?? vibrationIntensity,
                layout: forGame ? games[gameLayoutKey] : profile.layout || ""
            })
            if (forGame) tunedPad.gameLayout = games[gameLayoutKey]
            return tunedPad
        }
        readonly property var availableControllers: basePads.map(pad => tuned(pad))
        property int inputControllerId: 0
        readonly property var controllers: inputControllerId === 0 ? availableControllers
            : availableControllers.filter(controller => controller.instanceId === inputControllerId)
        readonly property int controllerCount: controllers.length
        property bool shellCaptureEnabled: true
        property bool inputSuspended: false
        property bool shellInputBlocked: false
        readonly property bool shellInputDraining: false
        property bool leftStickNavigationEnabled: true
        property var samples: ({})
        property int rumbles: 0
        function stickSample(instanceId) { return samples[instanceId] || ({}) }
        function testRumble(instanceId) { rumbles += 1; return true }
        signal controllerActivity()
        signal shellInputSkipRequested()
        signal controllerActivityDetailed(string device, string control, int value)
    }

    function check(ok, message) { if (!ok) throw new Error("Stream controllers: " + message) }
    function find(item, name) {
        if (!item) return null
        if (item.objectName === name) return item
        for (const child of item.children || []) {
            const result = find(child, name)
            if (result) return result
        }
        return null
    }
    function need(name) {
        const item = find(parent, name)
        check(item !== null, name + " exists")
        return item
    }
    function argument(name, fallback) {
        const args = Qt.application.arguments
        const index = args.indexOf(name)
        return index >= 0 && index + 1 < args.length ? args[index + 1] : fallback
    }
    function profiles() { return ShellStore.settings.controllerProfiles || ({}) }
    function pad(id) { return input.availableControllers.find(entry => entry.instanceId === id) }
    function streamAlive() {
        return find(parent, "streamSurfaceHost") === video && ShellStore.streamState === "streaming"
            && ShellStore.activeSession && ShellStore.activeSession.sessionId === sessionId
    }
    function press(value, keyModifiers) {
        key = value
        modifiers = keyModifiers || 0
    }

    function checkCombinedMenuNavigation() {
        const generation = need("streamFrameGenerationControl")
        const pointer = need("streamPointerLockRow")
        const generationVisible = generation.visible
        const pointerVisible = pointer.visible
        let menu = generation
        while (menu && typeof menu.moveMain !== "function") menu = menu.parent
        check(menu !== null, "the production menu navigation owner exists")
        generation.visible = true
        pointer.visible = true
        generation.parent.forceLayout()
        pointer.parent.forceLayout()
        need("streamFullscreenControl").forceActiveFocus()
        menu.moveMain(1)
        check(generation.activeFocus, "Down reaches frame generation after the fullscreen tile")
        menu.moveMain(1)
        check(need("streamQualityRow").activeFocus, "Down leaves frame generation for Stream quality")
        need("streamStatsRow").forceActiveFocus()
        menu.moveMain(0)
        check(need("streamControllersRow").activeFocus, "Up returns from Statistics to Controllers")
        need("streamConsoleModeRow").forceActiveFocus()
        menu.moveMain(1)
        check(pointer.activeFocus, "Down reaches pointer lock after console mode")
        menu.moveMain(1)
        check(need("streamLeaveRow").activeFocus, "Down leaves pointer lock for Leave stream")
        menu.moveMain(1)
        check(need("streamEndSessionRow").activeFocus, "Down reaches End session last")
        menu.moveMain(0)
        menu.moveMain(0)
        check(pointer.activeFocus, "Up returns from End session to pointer lock")
        generation.visible = false
        pointer.visible = false
        generation.parent.forceLayout()
        pointer.parent.forceLayout()
        need("streamFullscreenControl").forceActiveFocus()
        menu.moveMain(1)
        check(need("streamSoundControl").activeFocus, "Down reaches the last tile without frame generation")
        menu.moveMain(1)
        check(need("streamQualityRow").activeFocus, "Down leaves the tiles for Stream quality")
        need("streamConsoleModeRow").forceActiveFocus()
        menu.moveMain(1)
        check(need("streamLeaveRow").activeFocus, "Down skips hidden pointer lock")
        generation.visible = generationVisible
        pointer.visible = pointerVisible
        need("streamMenuBackToGame").forceActiveFocus()
        need("streamMenuMainScroll").contentY = 0
        check(streamAlive(), "combined menu navigation preserves the stream and presenter")
    }

    function run(root) {
        parent = root
        ShellStore.streamerStartRequestId = sessionId
        ShellStore.streamInputPauseRequestId = sessionId
        ShellStore.settings = Object.assign({}, ShellStore.settings, {controllerProfiles: {},
            controllerLeftStickDeadzone: 5, controllerRightStickDeadzone: 5, controllerVibrationIntensity: 100})
        const owner = ShellStore.settingsOwnerState
        owner.confirmedSettings = Object.assign({}, owner.settings)
        owner.coreClient = settingsClient
        owner.ready = true
        ShellStore.selectedGame = {title: "Cyberpunk 2077", imageUrl: ""}
        ShellStore.catalogGames = [{id: "cyberpunk", title: "Cyberpunk 2077", launchAppId: "1091500", variants: []}]
        ShellStore.activeSession = {sessionId: sessionId, appId: "1091500", phase: "ready", status: 2,
            streamProfile: {height: 1440, codec: "av1"}, transportMode: "nvst",
            negotiatedStreamProfile: {width: 2560, height: 1440, fps: 120, codec: "AV1", colorQuality: "10bit_420", enableHdr: false}}
        ShellStore.nativeRuntimeReady = true
        ShellStore.streamer = {status: "streaming", sessionId: sessionId, fps: 120, bitrateMbps: 48,
            transport: "nvst", codec: "av1", mediaBackend: "vaapi"}
        ShellStore.streamState = "streaming"
        ShellStore.streamStartedAtMs = Date.now() - 5047000
        input.basePads = [xboxOne, dualSense]
        video = find(parent, "streamSurfaceHost")
        check(video !== null, "the desktop stream item is mounted")
        AppController.showOverlay("desktop-stream-menu")
        if (argument("--controller-scene", "") !== "") {
            AppController.showOverlay("")
            step = steps.length - 1
        }
        return true
    }

    readonly property var steps: [
        function() {
            const drawer = need("streamMenuDrawer")
            check(drawer.visible && drawer.x >= 0 && drawer.x < 40, "the drawer docks on the left edge")
            check(drawer.x + drawer.width <= parent.width * 0.45, "the game stays visible on the right")
            check(need("streamMenuScrim").width < parent.width, "the scrim only darkens the drawer side")
            check(need("streamMenuEdgeShadow").x >= drawer.x + drawer.width - 8, "the shadow falls onto the game")
            for (const name of ["streamMenuConnection", "streamMicrophoneControl", "streamAntiAfkControl",
                                "streamStatsControl", "streamFullscreenControl", "streamSoundControl",
                                "streamQualityRow", "streamPictureRow", "streamMouseRow", "streamControllersRow",
                                "streamStatsRow", "streamConsoleModeRow", "streamLeaveRow", "streamEndSessionRow"])
                check(need(name).visible, name + " is shown")
            check(!need("streamInviteRow").visible, "invites stay hidden while the service has none")
            check(need("streamMenuBackToGame").activeFocus, "Back to game starts focused")
            check(input.shellCaptureEnabled, "the open drawer keeps controller input away from the game")
            check(streamAlive(), "opening the drawer keeps the stream and the video item")
            const saved = ShellStore.streamer
            ShellStore.streamer = {status: "streaming", sessionId: sessionId, transport: "nvst",
                codec: "automatic", mediaBackend: "pending"}
            const card = need("streamMenuConnection")
            const found = []
            function walk(item) {
                if (!item) return
                if (item.text) found.push(item)
                for (const child of item.children || []) walk(child)
            }
            walk(card)
            const metrics = found.filter(item => item.text === qsTr("Measuring"))
            const meta = found.find(item => String(item.text).indexOf("NVST") >= 0)
            check(metrics.length >= 1 && meta, "the measuring card is missing its values")
            function box(item) {
                const point = item.mapToItem(card, 0, 0)
                return {x: point.x, y: point.y, r: point.x + item.width, b: point.y + item.height}
            }
            const metaBox = box(meta)
            for (const metric of metrics) {
                const metricBox = box(metric)
                check(metricBox.r <= metaBox.x + 1 || metricBox.b <= metaBox.y + 1 || metaBox.b <= metricBox.y + 1,
                    "a measuring value overlaps the transport line")
            }
            ShellStore.streamer = saved
            checkCombinedMenuNavigation()
        },
        function() {
            const window = parent.Window.window
            if (window.height !== 540) {
                window.width = 960
                window.height = 540
                need("streamMenuBackToGame").forceActiveFocus()
                return false
            }
            const end = need("streamEndSessionRow")
            const scroll = need("streamMenuMainScroll")
            const bar = need("streamMenuScrollbar")
            const drawer = need("streamMenuDrawer")
            check(scroll.interactive && bar.size < 1, "the short drawer offers a scroll bar")
            check(bar.x > scroll.x + scroll.width && bar.x + bar.width < drawer.width,
                "the scroll bar stays in the drawer gutter")
            if (endBeforeY < 0) {
                check(scroll.contentY === 0, "the short drawer was already scrolled")
                const before = end.mapToItem(scroll, 0, 0)
                endBeforeY = before.y
                check(before.y >= scroll.height,
                    "End session already fits in the short drawer y=" + before.y + " view=" + scroll.height)
            }
            if (!end.activeFocus) {
                check(shortTabs < 18, "Tab never reached End session on the short drawer")
                shortTabs += 1
                press(Qt.Key_Tab)
                return false
            }
            check(scroll.contentY > 0, "Tab did not scroll the short drawer, contentY=" + scroll.contentY)
            const local = end.mapToItem(scroll, 0, 0)
            check(local.y >= -1 && local.y + end.height <= scroll.height + 1,
                "End session is outside the scroll viewport y=" + local.y + " h=" + end.height + " view=" + scroll.height)
            check(streamAlive(), "scrolling to End session keeps the stream")
            window.width = 1600
            window.height = 900
            need("streamMenuBackToGame").forceActiveFocus()
            press(Qt.Key_Down)
        },
        function() {
            check(!need("streamMicrophoneControl").enabled, "the fixture has no microphone")
            check(need("streamAntiAfkControl").activeFocus, "Down skips the disabled microphone to Anti-AFK")
            press(Qt.Key_Return)
        },
        function() {
            check(ShellStore.antiAfkEnabled && need("streamAntiAfkControl").checked, "Enter flips Anti-AFK on")
            check(AppController.overlay === "desktop-stream-menu", "quick toggles keep the drawer open")
            press(Qt.Key_Return)
        },
        function() {
            check(!ShellStore.antiAfkEnabled, "Enter flips Anti-AFK off again")
            press(Qt.Key_Tab)
        },
        function() {
            check(need("streamStatsControl").activeFocus, "Tab walks the quick toggles in order")
            press(Qt.Key_Right)
        },
        function() {
            check(need("streamFullscreenControl").activeFocus, "Right moves across the toggle grid")
            press(Qt.Key_Down)
        },
        function() {
            check(need("streamSoundControl").activeFocus, "Down reaches the game sound tile")
            press(Qt.Key_Return)
        },
        function() {
            check(ShellStore.streamAudioMuted && !need("streamSoundControl").checked, "Enter mutes the game")
            check(ShellStore.backgroundStreamState.audioMuted, "the mute reaches the native audio state")
            press(Qt.Key_Return)
        },
        function() {
            check(!ShellStore.streamAudioMuted, "Enter turns the game sound back on")
            press(Qt.Key_Down)
        },
        function() {
            check(need("streamQualityRow").activeFocus, "Down leaves the tiles for Stream quality")
            press(Qt.Key_Return)
        },
        function() {
            const page = need("streamSettingsPage")
            if (!page.active || !need("streamBitrateSlider").control.activeFocus) return false
            check(page.draftBitrate === 75 && page.draftFps === "120" && page.draftResolution === "2560x1440",
                "the editor starts from the running stream")
            const sizes = need("streamResolutionChoice").options.map(option => option.value)
            check(sizes.indexOf("1920x1080") >= 0 && sizes[sizes.length - 1] === "2560x1440"
                && sizes.indexOf("3840x2160") < 0 && sizes.indexOf("1920x1200") < 0,
                "sizes keep the shape and stop at the one the session started with")
            check(!need("streamQualityApply").enabled, "nothing to apply yet")
            press(Qt.Key_Left)
        },
        function() {
            const page = need("streamSettingsPage")
            if (page.draftBitrate !== 74) return false
            check(page.currentBitrate === 75, "the draft is not saved")
            check(need("streamQualityApply").enabled, "a changed draft can be applied")
            need("streamQualityReset").clicked()
            check(page.draftBitrate === 75 && !page.draftChanged, "Undo changes goes back to the running stream")
            press(Qt.Key_Escape)
        },
        function() {
            check(!need("streamSettingsPage").active && need("streamQualityRow").activeFocus,
                "Esc steps back to the row that opened the page")
            need("streamMouseRow").clicked()
        },
        function() {
            if (!need("streamMouseSensitivity").control.activeFocus) return false
            press(Qt.Key_Right)
        },
        function() {
            if (Number(ShellStore.settings.mouseSensitivity) !== 1.05) return false
            press(Qt.Key_Escape)
        },
        function() {
            need("streamPictureRow").clicked()
            check(need("streamStretchRow").visible && !video.stretchToFill, "Picture starts without stretching")
            need("streamStretchRow").clicked()
            check(video.stretchToFill && need("streamStretchRow").checked, "Stretch to fill reaches the running picture")
            need("streamStretchRow").clicked()
            check(!video.stretchToFill, "Stretch to fill turns off again")
            press(Qt.Key_Escape)
        },
        function() {
            need("streamStatsRow").clicked()
            check(need("desktopStreamStats").visible, "the overlay previews while its settings are open")
            need("streamMetric-statsShowPing").clicked()
            check(ShellStore.settings.statsShowPing === false, "a metric can be hidden in the stream")
            need("streamMetric-statsShowPing").clicked()
            press(Qt.Key_Escape)
        },
        function() {
            check(!need("desktopStreamStats").visible, "the preview closes with the page")
            check(streamAlive(), "every page keeps the stream and the video item")
            need("streamControllersRow").forceActiveFocus()
        },
        function() {
            const row = need("streamControllersRow")
            check(row.subtitle === qsTr("%1 connected · dead zones and vibration").arg(2), "the row counts connected pads")
            press(Qt.Key_Return)
        },
        function() {
            const page = need("streamControllersPage")
            if (!page.active || !need("controllerPadTabs").activeFocus) return false
            check(!input.leftStickNavigationEnabled, "the left stick stops moving focus on the controller page")
            check(need("controllerTab-1").visible && need("controllerTab-2").visible, "both pads get a tab")
            check(page.selectedInstanceId === xboxOne.instanceId, "the page opens on P1")
            check(need("controllerProfileBadge").visible && !page.custom, "an untouched pad uses the defaults")
            press(Qt.Key_Right)
        },
        function() {
            check(need("streamControllersPage").selectedInstanceId === dualSense.instanceId, "Right on the tabs picks the next pad")
            press(Qt.Key_Tab)
        },
        function() {
            check(need("controllerLeftDeadzone").control.activeFocus, "Tab reaches the left dead zone slider")
            press(Qt.Key_Right)
        },
        function() {
            const saved = profiles()[dualSense.profileKey]
            if (!saved || saved.leftStickDeadzone !== 6) return false
            check(saved.rightStickDeadzone === undefined && saved.vibrationIntensity === undefined,
                "only the edited field becomes custom")
            check(saved.name === dualSense.name && saved.lastSeen > 0, "the profile records the pad name and time")
            check(pad(dualSense.instanceId).leftStickDeadzone === 6, "the new dead zone reaches ControllerInput for that pad")
            check(pad(xboxOne.instanceId).leftStickDeadzone === 5, "the other pad keeps the global dead zone")
            check(need("streamControllersPage").custom, "the badge switches to custom")
            press(Qt.Key_Escape)
        },
        function() {
            check(!need("streamControllersPage").active && need("streamControllersRow").activeFocus,
                "Esc steps back to the main page on the Controllers row")
            check(input.leftStickNavigationEnabled, "leaving the page gives the left stick back to navigation")
            check(streamAlive(), "pushing and popping the page keeps the stream")
            press(Qt.Key_Q, Qt.ControlModifier | Qt.ShiftModifier)
        },
        function() {
            if (AppController.overlay !== "desktop-stream-exit-confirm") return false
            check(streamAlive(), "Ctrl+Shift+Q only asks; the stream keeps running")
            AppController.showOverlay("desktop-stream-menu")
            return true
        },
        function() {
            if (!need("streamMenuBackToGame").activeFocus) return false
            press(Qt.Key_Escape)
        },
        function() {
            if (AppController.overlay !== "") return false
            check(streamAlive(), "closing the drawer keeps the stream and the video item")
            return true
        },
        function() {
            AppController.showOverlay("desktop-stream-menu")
            need("streamControllersRow").clicked()
            const page = need("streamControllersPage")
            check(page.active, "clicking Controllers opens the page")
            need("controllerTab-2")
            page.selectedInstanceId = dualSense.instanceId
            input.basePads = [xboxOne]
            check(page.selectedInstanceId === xboxOne.instanceId, "a dropped pad hands the page to the next pad")
            check(need("controllerDisconnectedNotice").visible
                && need("controllerDisconnectedNotice").title === qsTr("%1 disconnected").arg(dualSense.name),
                "a pad disconnecting mid-edit is named calmly")
            check(profiles()[dualSense.profileKey].leftStickDeadzone === 6, "its saved values stay")
            input.basePads = [xboxOne, dualSense]
            check(!need("controllerDisconnectedNotice").visible, "the notice clears when the pad returns")
            input.basePads = []
            check(need("noControllerState").visible, "no pads shows the calm empty state")
            check(need("controllerDefaultLeftDeadzone").visible, "the defaults stay editable without a pad")
            check(!need("controllerPadTabs").visible, "no tabs without pads")
            need("controllerDefaultVibration").committed(70)
            check(ShellStore.settings.controllerVibrationIntensity === 70, "the empty state edits the global default")
            need("controllerDefaultVibration").committed(100)
            input.basePads = [xboxOne, dualSense, xboxTwin, genericPad]
            page.selectedInstanceId = xboxTwin.instanceId
            check(need("controllerSharedProfileNotice").visible, "identical pads without a serial say they share one profile")
            check(page.sharedWith.length === 1 && page.sharedWith[0].instanceId === xboxOne.instanceId,
                "P3 shares with P1")
            page.selectedInstanceId = dualSense.instanceId
            check(!need("controllerSharedProfileNotice").visible, "a pad with a serial has its own profile")
            need("controllerResetPad").clicked()
            check(profiles()[dualSense.profileKey] === undefined, "Reset removes the pad's own values")
            check(pad(dualSense.instanceId).leftStickDeadzone === 5, "a reset pad follows the global value again")
            page.selectedInstanceId = xboxOne.instanceId
            need("controllerVibration").committed(30)
            check(pad(xboxTwin.instanceId).vibrationIntensity === 30, "a change on P1 also reaches its identical twin")
            need("controllerApplyAll").clicked()
            for (const entry of input.availableControllers)
                check(entry.vibrationIntensity === 30, "Apply to all copies the values to " + entry.name)
            need("controllerTestVibration").clicked()
            check(input.rumbles === 1, "Test rumbles the selected pad")
            need("controllerPlayerOne").clicked()
            check(input.inputControllerId === xboxOne.instanceId, "the Player 1 switch selects this pad only")
            need("controllerPlayerOne").clicked()
            check(input.inputControllerId === 0, "the Player 1 switch releases the other pads")
            page.selectedInstanceId = dualSense.instanceId
            need("controllerPlayerOne").clicked()
            check(input.inputControllerId === dualSense.instanceId, "Player 1 locks to the DualSense")
            input.basePads = [xboxOne, xboxTwin, genericPad]
            check(need("controllerPlayerOne").visible && need("controllerPlayerOne").playerOne
                && need("controllerPlayerOne").text === qsTr("Player 1 pad disconnected"),
                "a lock on a disconnected pad stays visible instead of reading off")
            const before = JSON.stringify(profiles())
            page.writePad(null, {vibrationIntensity: 40})
            check(JSON.stringify(profiles()) === before, "a commit after the selected pad dropped writes nothing")
            need("controllerPlayerOne").clicked()
            check(input.inputControllerId === 0, "turning the stale lock off releases the remaining pads")
            check(need("controllerPlayerOne").text === qsTr("Only this pad is Player 1"), "the row returns to normal")
            check(streamAlive(), "edge states never touch the stream")
            ShellStore.settings = Object.assign({}, ShellStore.settings, {controllerProfiles: {}})
            AppController.showOverlay("")
            return true
        },
        function() {
            AppController.showOverlay("desktop-stream-menu")
            need("streamControllersRow").clicked()
            const page = need("streamControllersPage")
            check(page.active, "Controllers opens for the customise checks")
            input.basePads = [xboxOne, steamPad]
            page.selectedInstanceId = xboxOne.instanceId
            check(!need("controllerCustomiseLabel").visible, "a pad without extra controls has no customise block")
            check(!need("controllerGyroMode").visible && !need("controllerPadMode-0").visible,
                "a pad without gyro or trackpads hides the customise rows")
        },
        function() {
            const page = need("streamControllersPage")
            page.selectedInstanceId = steamPad.instanceId
            check(need("controllerCustomiseLabel").visible, "the Steam Controller shows the customise block")
            check(need("controllerBind-paddle1").visible && need("controllerBind-paddle1").title === "R4",
                "the Steam Controller's paddle 1 is labelled R4")
            check(!need("controllerGyroActivation").visible && !need("controllerGyroSensitivity").visible,
                "gyro activation and sensitivity wait for a gyro mode")
            check(!need("controllerPadSensitivity-0").visible && !need("controllerPadSensitivity-1").visible,
                "trackpad sensitivity waits for a trackpad mode")
            need("controllerBind-paddle1").control.forceActiveFocus()
            press(Qt.Key_Right)
        },
        function() {
            const saved = profiles()[steamPad.profileKey]
            if (!saved || saved.bindPaddle1 !== "pad:a") return false
            check(need("controllerBind-paddle1").value === "pad:a", "the binding row shows the saved value")
            check(need("streamControllersPage").custom, "a binding makes the pad custom")
            need("controllerGyroMode").control.forceActiveFocus()
            press(Qt.Key_Right)
        },
        function() {
            const saved = profiles()[steamPad.profileKey]
            if (!saved || saved.gyroMode !== "mouse") return false
            check(need("controllerGyroActivation").visible && need("controllerGyroSensitivity").visible,
                "gyro activation and sensitivity appear once gyro is on")
            need("controllerPadMode-1").control.forceActiveFocus()
            press(Qt.Key_Right)
        },
        function() {
            const saved = profiles()[steamPad.profileKey]
            if (!saved || saved.rightPadMode !== "mouse") return false
            check(need("controllerPadSensitivity-1").visible, "trackpad sensitivity appears once its trackpad leaves Off")
            check(!need("controllerPadSensitivity-0").visible, "the left trackpad keeps its own sensitivity hidden")
            need("controllerTestVibration").forceActiveFocus()
            press(Qt.Key_Tab)
        },
        function() {
            const order = ["controllerBind-paddle1", "controllerBind-paddle2", "controllerBind-paddle3", "controllerBind-paddle4",
                "controllerBind-misc1", "controllerBind-touchpad", "controllerBind-misc2", "controllerGyroMode",
                "controllerGyroActivation", "controllerGyroSensitivity", "controllerPadMode-0", "controllerPadSensitivity-0",
                "controllerPadMode-1", "controllerPadSensitivity-1"].filter(name => need(name).visible)
            if (customiseWalk < order.length) {
                check(need(order[customiseWalk]).control.activeFocus, order[customiseWalk] + " follows the Test button on Tab")
                customiseWalk += 1
                press(Qt.Key_Tab)
                return false
            }
            check(need("controllerFindLayouts").activeFocus, "Tab after the customise rows reaches Find layouts")
            press(Qt.Key_Tab)
        },
        function() {
            check(need("controllerPlayerOne").activeFocus, "Tab after Find layouts reaches Player 1")
        },
        function() {
            check(!need("controllerLayout").visible, "no imported layouts means no Layout row")
            check(need("controllerBind-paddle1").visible, "the Steam pad keeps its bindings without a layout")
            acceptanceLayout = SteamLayouts.importText('"controller_mappings" { "title" "Acceptance Layout" "group" { "id" "0" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press Q" } } } } } } "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "button_diamond active" } } }')
            check(acceptanceLayout !== "", "the acceptance layout imports")
        },
        function() {
            if (!need("controllerLayout").visible) return false
            const page = need("streamControllersPage")
            page.selectedInstanceId = xboxOne.instanceId
            check(need("controllerLayout").visible, "a plain pad can pick an imported layout")
            page.selectedInstanceId = steamPad.instanceId
            need("controllerLayout").control.forceActiveFocus()
            press(Qt.Key_Right)
        },
        function() {
            const saved = profiles()[steamPad.profileKey]
            if (!saved || saved.layout !== acceptanceLayout) return false
            check(need("streamControllersPage").custom, "a layout makes the pad custom")
            check(find(parent, "controllerBind-paddle1") === null, "a layout hides the pad's own bindings")
            check(need("controllerLayoutNotice").visible && need("controllerLayoutNotice").title === "Acceptance Layout",
                "the layout notice names the chosen layout")
            check(need("controllerLayout").value === acceptanceLayout, "the Layout row shows the chosen layout")
            const game = need("controllerGameLayout")
            check(input.gameTitle === "Cyberpunk 2077", "the streamed game's title reaches the input owner")
            // A game started from the Store or favourites is not in the account library.
            const savedCatalog = ShellStore.catalogGames
            const savedGame = ShellStore.selectedGame
            ShellStore.catalogGames = []
            ShellStore.selectedGame = {title: "Cyberpunk 2077", variants: [{id: "1091500"}], selectedVariantIndex: 0}
            check(input.gameTitle === "Cyberpunk 2077", "a streamed game outside the library keeps its title")
            ShellStore.selectedGame = {title: "Portal 2", variants: [{id: "620"}], selectedVariantIndex: 0}
            check(input.gameTitle === "", "a selected game that is not the streamed one lends no title")
            ShellStore.selectedGame = {title: qsTr("Your running game"), launchAppId: "1091500", variants: [],
                selectedVariantIndex: -1}
            check(input.gameTitle === "", "the placeholder for an unknown running game is not a game title")
            ShellStore.catalogGames = savedCatalog
            ShellStore.selectedGame = savedGame
            check(input.gameTitle === "Cyberpunk 2077", "the library title returns")
            check(game.visible && game.title === qsTr("For %1").arg("Cyberpunk 2077"), "the pad offers a layout for this game")
            check(game.value === "*" && game.currentLabel === qsTr("Same as other games"),
                "without a choice for this game the general layout applies")
            game.control.forceActiveFocus()
            press(Qt.Key_Right)
        },
        function() {
            const saved = profiles()[steamPad.profileKey]
            if (!saved || !saved.gameLayouts || saved.gameLayouts["cyberpunk 2077"] !== "") return false
            const page = need("streamControllersPage")
            check(saved.layout === acceptanceLayout, "the general layout stays chosen")
            check(page.selectedLayout === "" && !need("controllerLayoutNotice").visible,
                "Made in OpenNOW for this game turns the layout off while it streams")
            check(need("controllerBind-paddle1").visible, "the pad's own bindings return for this game")
            check(need("controllerLayout").value === acceptanceLayout, "the Layout row still shows the general layout")
            press(Qt.Key_Right)
        },
        function() {
            const saved = profiles()[steamPad.profileKey]
            if (!saved || !saved.gameLayouts || saved.gameLayouts["cyberpunk 2077"] !== acceptanceLayout) return false
            check(need("controllerGameLayout").value === acceptanceLayout, "the game row shows the layout chosen for it")
            check(need("controllerLayoutNotice").visible && need("controllerLayoutNotice").title === "Acceptance Layout",
                "the notice follows the layout chosen for the game")
            input.gameTitle = "Portal 2"
            check(need("controllerGameLayout").title === qsTr("For %1").arg("Portal 2")
                && need("controllerGameLayout").value === "*", "another game has no choice of its own")
            check(need("streamControllersPage").selectedLayout === acceptanceLayout, "another game uses the general layout")
            input.gameTitle = "Cyberpunk 2077"
            need("controllerGameLayout").picked("*")
            const after = profiles()[steamPad.profileKey]
            check(after.gameLayouts === undefined && after.layout === acceptanceLayout,
                "Same as other games removes the game's entry and keeps the general layout")
            input.gameTitle = ""
            check(!need("controllerGameLayout").visible, "without a game there is no per-game row")
            input.gameTitle = "Cyberpunk 2077"

            const menus = need("streamLayoutMenus")
            check(!menus.enabled, "the layout overlay never takes input")
            check(!need("streamLayoutActionSet").visible, "no action set is named before a change")
            actionSetShownAt = Date.now()
            input.steamActionSetChanged("Flying")
            check(menus.actionSet === "Flying" && menus.actionSetShown && need("streamLayoutActionSet").visible,
                "a set change names the new set")
        },
        function() {
            const menus = need("streamLayoutMenus")
            if (menus.actionSetShown) return false
            check(Date.now() - actionSetShownAt >= 1400, "the set's name stays up for about 1.5 s")
            SteamLayouts.remove(acceptanceLayout)
        },
        function() {
            if (need("controllerLayout").visible) return false
            check(!need("controllerLayout").visible, "removing the last layout hides the Layout row")
        },
        function() {
            ShellStore.settings = Object.assign({}, ShellStore.settings, {controllerProfiles: {}})
            AppController.showOverlay("")
            return true
        },
        function() {
            // A layout input re-bound to Toggle stats steps the statistics overlay like the shortcut.
            input.streamShortcutRequested("toggle-stats")
            check(AppController.overlay === "desktop-stream-stats", "a pad's Toggle stats opens the statistics")
            input.streamShortcutRequested("toggle-stats")
            check(AppController.overlay === "desktop-stream-stats-expanded", "and expands them")
            input.streamShortcutRequested("toggle-stats")
            check(AppController.overlay === "", "and closes them")
            check(streamAlive(), "toggling statistics from the pad keeps the stream")
        },
        function() {
            if (!fixture.sceneReady && AppController.overlay !== "") return false
            return fixture.scene()
        }
    ]

    property int shortTabs: 0
    property int customiseWalk: 0
    property string acceptanceLayout: ""
    property real actionSetShownAt: 0
    // Stands in for the game behind the layout overlay in the action-set picture.
    property Component sceneBackdrop: Component {
        Rectangle {
            anchors.fill: parent
            z: -0.5
            gradient: Gradient {
                GradientStop { position: 0; color: "#1B3350" }
                GradientStop { position: 0.57; color: "#DDA66A" }
                GradientStop { position: 1; color: "#181713" }
            }
        }
    }
    property real endBeforeY: -1
    property bool sceneReady: false
    property int sceneTicks: 0
    function scene() {
        const name = argument("--controller-scene", "")
        if (name === "") return true
        if (sceneReady) {
            applySceneInput(name)
            if (name === "main-generation-pointer" && sceneTicks === 0) {
                check(parent.Window.window.visibility === (Qt.application.arguments.indexOf("--fullscreen") >= 0
                    ? Window.FullScreen : Window.Windowed), "the combined menu uses the requested window mode")
                checkCombinedMenuNavigation()
            }
            return ++sceneTicks >= 12
        }
        const padCount = Number(argument("--controller-pads", "2"))
        input.basePads = [xboxOne, dualSense, xboxTwin, genericPad].slice(0, padCount)
        input.samples = {
            [xboxOne.instanceId]: {leftX: 0.05, leftY: -0.03, rightX: 0.62, rightY: -0.33,
                leftOutX: 0, leftOutY: 0, rightOutX: 0.61, rightOutY: -0.32},
            [dualSense.instanceId]: {leftX: -0.42, leftY: 0.28, rightX: 0.02, rightY: 0.01,
                leftOutX: -0.39, leftOutY: 0.25, rightOutX: 0, rightOutY: 0},
            [xboxTwin.instanceId]: {leftX: -0.2, leftY: 0.5, rightX: 0.03, rightY: -0.02,
                leftOutX: -0.14, leftOutY: 0.44, rightOutX: 0, rightOutY: 0}
        }
        ShellStore.settings = Object.assign({}, ShellStore.settings, {controllerProfiles: {
            [xboxOne.profileKey]: {name: xboxOne.name, leftStickDeadzone: 8, vibrationIntensity: 70, lastSeen: 1}
        }})
        parent.Window.window.requestActivate()
        AppController.showOverlay("desktop-stream-menu")
        if (name === "main-generation-pointer") {
            need("streamFrameGenerationControl").visible = true
            need("streamPointerLockRow").visible = true
        }
        const page = need("streamControllersPage")
        if (name === "game-layout" || name === "action-set") {
            const layout = title => '"controller_mappings" { "title" "' + title + '" "group" { "id" "0" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press Q" } } } } } } "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "button_diamond active" } } }'
            const general = SteamLayouts.importText(layout("Acceptance Layout"))
            const forGame = SteamLayouts.importText(layout("Night City Driving"))
            input.basePads = [xboxOne, steamPad]
            ShellStore.settings = Object.assign({}, ShellStore.settings, {controllerProfiles: {
                [steamPad.profileKey]: {name: steamPad.name, layout: general,
                    gameLayouts: {"cyberpunk 2077": forGame}, lastSeen: 2}
            }})
        }
        if (name === "game-layout") {
            need("streamControllersRow").clicked()
            page.selectedInstanceId = steamPad.instanceId
        }
        if (name === "action-set") {
            AppController.showOverlay("")
            ShellStore.streamer = Object.assign({}, ShellStore.streamer, {firstFrameLatencyMs: 120})
            sceneBackdrop.createObject(video.parent)
            input.steamMenus = [{id: "15:right_trackpad", left: false, radial: true, title: "Mounts",
                items: ["Raptor", "Skimmer", "Griffon", "Jackal"], selected: 1, columns: 2}]
            input.steamActionSetChanged("Flying")
        }
        const editor = {quality: "streamQualityRow", picture: "streamPictureRow", mouse: "streamMouseRow", stats: "streamStatsRow"}[name.split("-")[0]]
        if (editor) need(editor).clicked()
        if (name.indexOf("controllers") === 0 || name === "disconnect" || name === "four") {
            need("streamControllersRow").clicked()
            if (name === "four") page.selectedInstanceId = xboxTwin.instanceId
            if (name === "disconnect") {
                page.selectedInstanceId = dualSense.instanceId
                input.basePads = [xboxOne]
            }
        }
        applySceneInput(name)
        sceneReady = true
        return false
    }
    function applySceneInput(name) {
        AppController.inputMode = name.endsWith("gamepad") ? "controller"
            : name.endsWith("keyboard") ? "keyboard" : "pointer"
        if (name === "main-keyboard") need("streamAntiAfkControl").forceActiveFocus()
        if (name === "controllers-keyboard") need("controllerLeftDeadzone").control.forceActiveFocus()
        if (name === "game-layout") need("controllerGameLayout").control.forceActiveFocus()
    }

    function advance() {
        if (step >= steps.length) return 1
        const result = steps[step]()
        if (result !== false) step += 1
        return step >= steps.length ? 1 : 0
    }
}
