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

    // MARK: The field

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
