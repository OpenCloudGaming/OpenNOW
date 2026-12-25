import UIKit
import XCTest
@testable import OpenNOWiOS

/// The iOS keyboard typing straight into the game: what each edit of its hidden field sends.
final class StreamLiveKeyboardTests: XCTestCase {
    private typealias Keyboard = NativeStreamLiveKeyboard

    // MARK: Edits

    func testAnEditIsWhatWasTakenOffTheEndAndWhatWasTyped() {
        for (old, new, deleted, inserted) in [
            ("", "a", 0, "a"), ("ab", "a", 1, ""), ("hello wrld", "hello world ", 3, "orld "),
            ("하", "한", 1, "한"), ("same", "same", 0, ""), ("👍🏽", "", 1, "")
        ] {
            let edit = Keyboard.edit(from: old, to: new)
            XCTAssertEqual(edit.deleted, deleted, "\(old) to \(new)")
            XCTAssertEqual(edit.inserted, inserted, "\(old) to \(new)")
        }
    }

    func testSingleLettersArePressedAndWordsAreTyped() {
        XCTAssertEqual(actions("e"), [.key(0x45, [])])
        XCTAssertEqual(actions("7"), [.key(0x37, [])])
        XCTAssertEqual(actions(" "), [.key(0x20, [])])
        XCTAssertEqual(actions("E"), [.text("E")])
        XCTAssertEqual(actions("é"), [.text("é")])
        XCTAssertEqual(actions("?"), [.text("?")])
        XCTAssertEqual(actions("hello "), [.text("hello ")])
        XCTAssertEqual(actions("한", deleted: 1), [.key(0x08, []), .text("한")])
        XCTAssertEqual(actions("ß", modifiers: [.ctrl]), [.text("ß")], "uppercases to two letters")
        // An AZERTY letter is not on its US key, but a shortcut names the key itself.
        XCTAssertEqual(actions("a", layout: "fr-FR"), [.text("a")])
        XCTAssertEqual(actions("a", modifiers: [.ctrl], layout: "fr-FR"), [.key(0x41, [.ctrl])])
    }

    func testAModifierIsHeldForOneKey() {
        XCTAssertEqual(actions("c", modifiers: [.ctrl]), [.key(0x43, [.ctrl])])
        XCTAssertEqual(actions("", deleted: 2, modifiers: [.ctrl]), [.key(0x08, [.ctrl]), .key(0x08, [])])
    }

    // MARK: Pressing keys

    func testAKeyIsHeldForSeveralFramesInOrderWithText() {
        let game = Game()
        game.bridge.sendUnicodeText("hi")
        game.bridge.pressKey(virtualKey: 0x43, modifiers: [.ctrl])
        XCTAssertEqual(game.events, ["'h'"])
        game.tick(3)
        XCTAssertEqual(game.events, ["'h'", "'i'", "+a2 m02", "+43 m02"])
        game.tick(2)
        XCTAssertEqual(game.events.count, 4, "still down")
        game.tick(2)
        XCTAssertEqual(game.events.suffix(2), ["-43 m02", "-a2 m00"])
        XCTAssertFalse(game.running)
    }

    /// A key left down on the host would walk the player into a wall.
    func testDroppingPendingInputLetsGoOfHeldKeys() {
        let game = Game()
        game.bridge.pressKey(virtualKey: 0x43, modifiers: [.ctrl])
        game.tick(1)
        game.bridge.cancelPendingText()
        XCTAssertEqual(game.events, ["+a2 m02", "+43 m02", "-43 m02", "-a2 m00"])
        game.bridge.pressKey(virtualKey: 0x45)
        XCTAssertEqual(game.bridge.drainHeldKeys().count, 1, "handed over for a closing connection, not sent")
        XCTAssertEqual(game.events.last, "+45 m00")
        game.bridge.pressKey(virtualKey: 0x45)
        game.bridge.pasteUnicodeText("x")
        game.tick(10)
        XCTAssertEqual(game.events.suffix(3), ["+45 m00", "-45 m00", "'x'"], "a paste waits for the key")
    }

    func testAHeldKeyStaysDownUntilLetGo() {
        let game = Game()
        game.bridge.holdKey(virtualKey: 0x26)
        game.tick(20)
        XCTAssertEqual(game.events, ["+26 m00"])
        game.bridge.holdKey(virtualKey: 0x27)
        game.tick(20)
        game.bridge.sendUnicodeText("hi")
        game.tick(5)
        game.bridge.releaseKey(virtualKey: 0x26)
        XCTAssertEqual(game.events, ["+26 m00", "+27 m00", "'h'", "'i'", "-26 m00"], "each key on its own")
        game.bridge.releaseKey(virtualKey: 0x27)
        XCTAssertEqual(game.events.last, "-27 m00")
        XCTAssertFalse(game.running)

        game.bridge.holdKey(virtualKey: 0x26)
        game.bridge.releaseKey(virtualKey: 0x26)
        game.tick(2)
        XCTAssertEqual(game.events.count, 7, "a quick tap still lasts long enough to be seen")
        game.tick(1)
        XCTAssertEqual(game.events.last, "-26 m00")
    }

    func testAKeyLetGoEarlyStaysDownForItsWholeTime() {
        for ticks in 0..<NativeStreamTextTypist.keyHoldFrames {
            let game = Game()
            game.bridge.holdKey(virtualKey: 0x26)
            game.tick(ticks)
            game.bridge.releaseKey(virtualKey: 0x26)
            game.tick(NativeStreamTextTypist.keyHoldFrames - ticks - 1)
            XCTAssertEqual(game.events, ["+26 m00"], "let go after \(ticks) frames")
            game.tick(1)
            XCTAssertEqual(game.events, ["+26 m00", "-26 m00"], "let go after \(ticks) frames")
            XCTAssertFalse(game.running)
        }
    }

    func testAHeldModifierAppliesToOtherKeys() {
        let game = Game()
        game.bridge.holdKey(virtualKey: 0xa0)
        XCTAssertEqual(game.bridge.heldModifiers, [.shift])
        game.bridge.pressKey(virtualKey: 0x57, modifiers: [.shift])
        game.tick(10)
        game.bridge.releaseKey(virtualKey: 0xa0)
        XCTAssertEqual(game.events, ["+a0 m01", "+57 m01", "-57 m01", "-a0 m00"], "shift is not pressed twice")

        game.bridge.holdKey(virtualKey: 0xa0)
        game.bridge.cancelPendingText()
        XCTAssertEqual(game.events.last, "-a0 m00")
        XCTAssertEqual(game.bridge.heldModifiers, [])
        game.bridge.releaseKey(virtualKey: 0xa0)
        XCTAssertEqual(game.events.count, 6, "let go once")
    }

    func testKeysLetGoInAnyOrderReportTheModifiersThatAreDown() {
        let game = Game()
        game.bridge.holdKey(virtualKey: 0xa0)
        game.tick(5)
        game.bridge.holdKey(virtualKey: 0x27)
        game.tick(5)
        game.bridge.releaseKey(virtualKey: 0xa0)
        game.bridge.releaseKey(virtualKey: 0x27)
        XCTAssertEqual(game.events, ["+a0 m01", "+27 m01", "-a0 m00", "-27 m00"])
    }

    func testAModifierLetGoAtOnceStillAppliesToTheKeyJustPressed() {
        let game = Game()
        game.bridge.holdKey(virtualKey: 0xa0)
        game.bridge.holdKey(virtualKey: 0x27)
        game.bridge.releaseKey(virtualKey: 0xa0)
        game.bridge.releaseKey(virtualKey: 0x27)
        game.tick(20)
        XCTAssertEqual(game.events.prefix(2), ["+a0 m01", "+27 m01"])
        XCTAssertEqual(Set(game.events.suffix(2).map { $0.prefix(3) }), ["-a0", "-27"])
        XCTAssertEqual(game.events.count, 4)
        XCTAssertFalse(game.running)
    }

    func testATappedModifierAppliesToOneHeldKeyOnly() {
        let game = Game()
        game.bridge.holdKey(virtualKey: 0x26, modifiers: [.shift])
        game.tick(20)
        XCTAssertEqual(game.events, ["+a0 m01", "+26 m01"], "down as long as its key")
        game.bridge.holdKey(virtualKey: 0x27)
        game.tick(20)
        XCTAssertEqual(game.events.suffix(2), ["-a0 m00", "+27 m00"], "but not for the next one")
        game.bridge.releaseKey(virtualKey: 0x26)
        game.bridge.releaseKey(virtualKey: 0x27)
        XCTAssertEqual(game.events.suffix(2), ["-26 m00", "-27 m00"])

        game.bridge.holdKey(virtualKey: 0x26, modifiers: [.shift])
        game.bridge.releaseKey(virtualKey: 0x26)
        game.tick(20)
        XCTAssertEqual(game.events.suffix(4), ["+a0 m01", "+26 m01", "-26 m01", "-a0 m00"])
        XCTAssertFalse(game.running)
    }

    func testAPasteDoesNotKeepAKeyDown() {
        let game = Game()
        for key: UInt16 in [0x26, 0xa2] {
            game.bridge.holdKey(virtualKey: key)
            game.tick(5)
        }
        game.bridge.pasteUnicodeText("long")
        game.bridge.releaseKey(virtualKey: 0x26)
        game.bridge.releaseKey(virtualKey: 0xa2)
        XCTAssertEqual(game.events, ["+26 m00", "+a2 m02", "'l'", "-26 m02", "-a2 m00"])
        game.tick(5)
        XCTAssertEqual(game.events.suffix(3), ["'o'", "'n'", "'g'"], "and the paste goes on")
    }

    // MARK: The key bar

    @MainActor
    func testTheKeyBarShowsItsKeysAtEveryWidth() throws {
        let bar = NativeStreamKeyBar()
        var keys: [String] = []
        bar.onHoldKey = { keys.append("\($1 ? "+" : "-")\($0)") }
        let window = try show(bar)
        defer { window.isHidden = true }
        for width in [466.0, 669, 466, 951] {
            bar.frame = CGRect(x: 0, y: 0, width: width, height: NativeStreamKeyBar.height)
            bar.setNeedsLayout()
            bar.layoutIfNeeded()
            for label in ["Escape", "Control"] {
                XCTAssertTrue(try XCTUnwrap(bar.key(label)).isVisible(in: bar), "\(label) at \(width)")
            }
            if width >= 600 {
                XCTAssertTrue(try XCTUnwrap(bar.key("Right arrow")).isVisible(in: bar), "arrows at \(width)")
            }
        }
        let up = try XCTUnwrap(bar.key("Up arrow"))
        up.sendActions(for: .touchDown)
        XCTAssertEqual(keys, ["+38"])
        up.sendActions(for: .touchUpInside)
        XCTAssertEqual(keys, ["+38", "-38"])
        up.sendActions(for: .touchDown)
        bar.removeFromSuperview()
        XCTAssertEqual(keys.suffix(2), ["+38", "-38"], "a bar that goes away lets go of its keys")
    }

    @MainActor
    func testModifiersAreHeldForKeysPressedMeanwhile() throws {
        let bar = NativeStreamKeyBar()
        var keys: [String] = []
        bar.onHoldKey = { keys.append("\($1 ? "+" : "-")\(String($0, radix: 16))") }
        bar.onModifier = { keys.append("tap \($0)") }
        let (ctrl, shift, up) = try (XCTUnwrap(bar.key("Control")), XCTUnwrap(bar.key("Shift")), XCTUnwrap(bar.key("Up arrow")))

        shift.sendActions(for: .touchDown)
        shift.sendActions(for: .touchUpInside)
        XCTAssertEqual(keys, ["tap shift"])

        keys = []
        shift.sendActions(for: .touchDown)
        up.sendActions(for: .touchDown)
        up.sendActions(for: .touchUpInside)
        shift.sendActions(for: .touchUpInside)
        XCTAssertEqual(keys, ["+a0", "+26", "-26", "-a0"], "held for the arrow, and not for the next key too")

        keys = []
        ctrl.sendActions(for: .touchDown)
        shift.sendActions(for: .touchDown)
        shift.sendActions(for: .touchUpInside)
        ctrl.sendActions(for: .touchCancel)
        RunLoop.main.run(until: Date() + 0.4)
        XCTAssertEqual(keys, ["tap shift"], "neither is left down")

        keys = []
        ctrl.sendActions(for: .touchDown)
        shift.sendActions(for: .touchDown)
        RunLoop.main.run(until: Date() + 0.4)
        ctrl.sendActions(for: .touchUpInside)
        shift.sendActions(for: .touchUpInside)
        XCTAssertEqual(Set(keys.prefix(2)), ["+a2", "+a0"])
        XCTAssertEqual(keys.suffix(2), ["-a2", "-a0"])
    }

    // MARK: The field

    @MainActor
    func testATouchedModifierIsDownBeforeALetter() throws {
        let field = NativeStreamKeyboardTextField()
        let bar = NativeStreamKeyBar()
        field.connect(bar)
        let window = try show(field)
        defer { window.isHidden = true }
        var events: [String] = []
        field.onHoldKey = { events.append("\($1 ? "+" : "-")\(String($0, radix: 16))") }
        field.onEdit = { events.append("-\($0)+\($1)") }
        XCTAssertTrue(field.becomeFirstResponder())
        let ctrl = try XCTUnwrap(bar.key("Control"))
        field.insertText("a")
        ctrl.sendActions(for: .touchDown)
        field.insertText("c")
        ctrl.sendActions(for: .touchUpInside)
        field.insertText("d")
        XCTAssertEqual(events, ["-0+a", "+a2", "-0+c", "-a2", "-0+d"])
    }

    @MainActor
    func testTheFieldRepeatsEditsInTheGame() throws {
        let field = NativeStreamKeyboardTextField()
        let window = try show(field)
        defer { window.isHidden = true }
        var edits: [String] = []
        field.onEdit = { edits.append("-\($0)+\($1)") }
        field.onKey = { edits.append("key \($0)") }
        XCTAssertTrue(field.becomeFirstResponder())

        field.deleteBackward()
        XCTAssertEqual(edits, ["-1+"], "delete works with nothing typed here")
        field.deleteBackward()
        XCTAssertEqual(edits, ["-1+", "-1+"], "and goes on working")
        XCTAssertTrue(field.hasText, "so the delete key repeats")
        edits = []
        field.insertText("a")
        field.insertText("b")
        field.deleteBackward()
        XCTAssertEqual(edits, ["-0+a", "-0+b", "-1+"])

        edits = []
        field.setMarkedText("に", selectedRange: NSRange(location: 1, length: 0))
        XCTAssertEqual(edits, [], "still being composed")
        field.insertText("日")
        XCTAssertEqual(edits, ["-0+日"])

        edits = []
        XCTAssertFalse(field.textFieldShouldReturn(field))
        XCTAssertEqual(edits, ["key 13"])

        edits = []
        field.insertText("a")
        field.insertText(" ")
        XCTAssertEqual(field.text, " ", "iOS has no word to end with a full stop on a second space")
        field.insertText(" ")
        XCTAssertEqual(edits, ["-0+a", "-0+ ", "-0+ "])
    }

    // MARK: Picture

    func testThePictureMovesUpOnlyAsFarAsNeeded() {
        func lift(_ picture: ClosedRange<CGFloat>, height: CGFloat, overlap: CGFloat, focus: CGFloat? = nil) -> CGFloat {
            Keyboard.pictureLift(containerHeight: height, picture: picture, keyboardOverlap: overlap, focusY: focus)
        }
        XCTAssertEqual(lift(0...400, height: 400, overlap: 0), 0)
        XCTAssertEqual(lift(300...520, height: 850, overlap: 380), 50, "fits: just clear of the keyboard")
        XCTAssertEqual(lift(100...320, height: 850, overlap: 380), 0)
        XCTAssertEqual(lift(0...400, height: 400, overlap: 250), 250, "the bottom, when nothing was tapped")
        XCTAssertEqual(lift(0...400, height: 400, overlap: 250, focus: 200), 125, "the tapped spot, centred")
        XCTAssertEqual(lift(0...400, height: 400, overlap: 250, focus: 20), 0)
        XCTAssertEqual(lift(0...400, height: 400, overlap: 250, focus: 390), 250)
    }

    func testSteppingThroughThePictureShowsAllOfIt() {
        var lifts: [CGFloat] = [250]
        repeat { lifts.append(Keyboard.nextLift(after: lifts.last!, covered: 250, visible: 150)) } while lifts.last! < 250
        XCTAssertEqual(lifts, [250, 0, 120, 240, 250])
    }

    // MARK: Helpers

    private func actions(_ inserted: String, deleted: Int = 0, modifiers: Set<NativeStreamKeyModifier> = [],
                         layout: String = "en-US") -> [NativeStreamLiveKeyboard.Action] {
        Keyboard.actions(deleted: deleted, inserted: inserted, modifiers: modifiers, layout: layout)
    }

    @MainActor
    private func show(_ field: UIView) throws -> UIWindow {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIViewController()
        window.makeKeyAndVisible()
        window.rootViewController?.view.addSubview(field)
        return window
    }
}

private extension UIView {
    func key(_ label: String) -> UIButton? {
        subviews.lazy.compactMap { ($0 as? UIButton)?.accessibilityLabel == label ? $0 as? UIButton : $0.key(label) }.first
    }

    /// Wholly inside `ancestor` and every scroll view on the way there.
    func isVisible(in ancestor: UIView) -> Bool {
        let clips = sequence(first: self, next: \.superview).prefix { $0 !== ancestor }.filter { $0 is UIScrollView } + [ancestor]
        return bounds.width >= 44 && clips.allSatisfy { $0.bounds.insetBy(dx: -0.5, dy: -0.5).contains(convert(bounds, to: $0)) }
    }
}

/// An input bridge with a hand-cranked clock, and what the game got from it.
private final class Game: NativeStreamInputSink {
    private(set) var events: [String] = []
    private var tickHandler: (() -> Void)?
    var running: Bool { tickHandler != nil }
    private(set) lazy var bridge: NativeStreamInputBridge = {
        let bridge = NativeStreamInputBridge(textTicker: { [unowned self] _, tick in
            tickHandler = tick
            return { [weak self] in self?.tickHandler = nil }
        })
        bridge.sink = self
        return bridge
    }()

    func tick(_ count: Int) { for _ in 0..<count { tickHandler?() } }

    func sendReliableInput(_ data: Data) {
        var bytes = [UInt8](data)
        if bytes.first == 0x23, bytes.count > 10, bytes[9] == 0x22 { bytes = Array(bytes[10...]) }
        if bytes.count >= 5, bytes[0] == 0x22, bytes[1] == 23 {
            events.append("'" + String(decoding: bytes[5...], as: UTF8.self) + "'")
        } else if bytes.count >= 18, bytes[0] == 3 || bytes[0] == 4 {
            events.append(String(format: "%@%02x m%02x", bytes[0] == 3 ? "+" : "-", bytes[5], bytes[7]))
        }
    }

    func sendPartiallyReliableInput(_ data: Data) {}
    func logInputEvent(_ message: String) {}
}
