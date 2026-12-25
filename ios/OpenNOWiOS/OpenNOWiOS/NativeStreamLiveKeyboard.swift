import Foundation
import SwiftUI

#if canImport(UIKit)
import UIKit
#endif

/// A modifier the key bar holds for the next key.
enum NativeStreamKeyModifier: CaseIterable {
    case ctrl, alt, shift

    var virtualKey: UInt16 {
        switch self {
        case .ctrl: return 0xa2
        case .alt: return 0xa4
        case .shift: return 0xa0
        }
    }

    var flag: UInt16 {
        switch self {
        case .ctrl: return NativeStreamKeyboardModifiers.ctrl
        case .alt: return NativeStreamKeyboardModifiers.alt
        case .shift: return NativeStreamKeyboardModifiers.shift
        }
    }
}

/// Turns what the iOS keyboard did to its hidden field into input for the game.
enum NativeStreamLiveKeyboard {
    static let backspace: UInt16 = 0x08
    static let enter: UInt16 = 0x0d

    enum Action: Equatable {
        case key(UInt16, Set<NativeStreamKeyModifier>)
        case text(String)
    }

    /// Layouts whose letters and digits sit where US English has them. On the others a letter's
    /// key is not where its US scan code says, so letters go as text there.
    private static let usLetterLayouts: Set<String> = ["en-US", "en-GB", "es-ES", "es-MX", "it-IT", "pt-PT", "pt-BR", "pl-PL"]

    /// What turned `old` into `new`: characters taken off the end, then text typed.
    static func edit(from old: String, to new: String) -> (deleted: Int, inserted: String) {
        let common = zip(old, new).prefix { $0 == $1 }.count
        return (old.count - common, String(new.dropFirst(common)))
    }

    /// A single letter, digit or space goes as a key press, because games ignore typed text when
    /// they wait for a key such as E or I. Everything else goes as text: whole words from a swipe
    /// or dictation, capitals, symbols and accents.
    static func actions(deleted: Int, inserted: String, modifiers: Set<NativeStreamKeyModifier>,
                        layout: String) -> [Action] {
        var held = modifiers
        var actions: [Action] = []
        for _ in 0..<max(0, deleted) {
            actions.append(.key(backspace, held))
            held = []
        }
        guard !inserted.isEmpty else { return actions }
        if inserted.count == 1, let character = inserted.first,
           let key = key(for: character, chord: !held.isEmpty, layout: layout) {
            actions.append(.key(key, held))
        } else {
            actions.append(.text(inserted))
        }
        return actions
    }

    private static func key(for character: Character, chord: Bool, layout: String) -> UInt16? {
        if character == " " { return 0x20 }
        guard chord || usLetterLayouts.contains(layout),
              let ascii = character.asciiValue else { return nil }
        switch ascii {
        case UInt8(ascii: "0")...UInt8(ascii: "9"): return UInt16(ascii)
        case UInt8(ascii: "a")...UInt8(ascii: "z"): return UInt16(ascii) - 0x20
        case UInt8(ascii: "A")...UInt8(ascii: "Z") where chord: return UInt16(ascii)
        default: return nil
        }
    }

    /// How far the picture moves up so the player sees where they type. A picture that fits above
    /// the keyboard moves just clear of it. A taller one centres `focusY`, the last place tapped,
    /// or shows its bottom, where games keep their chat, when that is not known.
    static func pictureLift(containerHeight: CGFloat, picture: ClosedRange<CGFloat>, keyboardOverlap: CGFloat,
                            focusY: CGFloat?) -> CGFloat {
        let visible = containerHeight - keyboardOverlap
        let covered = max(0, picture.upperBound - visible)
        guard keyboardOverlap > 0, covered > 0 else { return 0 }
        guard picture.upperBound - picture.lowerBound > visible, let focusY else { return covered }
        return min(max(focusY - visible / 2, 0), covered)
    }

    /// The next stop when stepping down a picture that does not fit, back to its top after the
    /// bottom. Stops overlap, so every part of the picture can be brought into view.
    static func nextLift(after lift: CGFloat, covered: CGFloat, visible: CGFloat) -> CGFloat {
        lift >= covered - 0.5 ? 0 : min(lift + max(1, visible * 0.8), covered)
    }
}

#if os(iOS) && canImport(WebRTC)
/// The iOS keyboard over the running stream, typing straight into the game.
struct NativeStreamKeyboardLayer: View {
    @ObservedObject var coordinator: NativeStreamCoordinator
    /// Keep the key bar below the fold of a half-open iPhone while the keyboard is down too.
    var keysBelowFold = false
    @State private var clearConfirmationVisible = false
    @State private var keyboardWasPresented = false

    var body: some View {
        NativeStreamKeyboardField(
            coordinator: coordinator,
            presented: coordinator.keyboardPresented,
            modifiers: coordinator.keyboardModifiers,
            coversPicture: coordinator.keyboardCoversPicture,
            barTop: keysBelowFold || coordinator.keyboardPresented ? coordinator.fold?.upperBound : nil,
            onClear: {
                if coordinator.keyboardClearNeedsConfirmation {
                    keyboardWasPresented = coordinator.keyboardPresented
                    clearConfirmationVisible = true
                } else {
                    coordinator.clearStreamText()
                }
            }
        )
        .alert("Clear the active text field?", isPresented: $clearConfirmationVisible) {
            Button("Clear Text", role: .destructive) { clear(disableFutureConfirmation: false) }
            Button("Clear and Don’t Ask Again", role: .destructive) { clear(disableFutureConfirmation: true) }
            Button("Cancel", role: .cancel) { coordinator.keyboardPresented = keyboardWasPresented }
        } message: {
            Text("OpenNOW will select all text in the focused game field and delete it.")
        }
    }

    private func clear(disableFutureConfirmation: Bool) {
        coordinator.clearStreamText(disableFutureConfirmation: disableFutureConfirmation)
        // The alert can take the keyboard down with it.
        coordinator.keyboardPresented = keyboardWasPresented
    }
}

private struct NativeStreamKeyboardField: UIViewRepresentable {
    let coordinator: NativeStreamCoordinator
    let presented: Bool
    let modifiers: Set<NativeStreamKeyModifier>
    let coversPicture: Bool
    let barTop: CGFloat?
    let onClear: () -> Void

    func makeUIView(context: Context) -> NativeStreamKeyboardHost {
        let host = NativeStreamKeyboardHost()
        let field = host.field
        field.inputBridge = coordinator.inputBridge
        field.onEdit = { [weak coordinator] in coordinator?.typeFromKeyboard(deleted: $0, inserted: $1) }
        field.onKey = { [weak coordinator] in coordinator?.pressKeyboardKey($0) }
        field.onHoldKey = { [weak coordinator] in coordinator?.holdKeyboardKey($0, down: $1) }
        field.onPresent = { [weak coordinator] in coordinator?.keyboardPresented = true }
        field.onDismissed = { [weak coordinator] in coordinator?.keyboardPresented = false }
        field.onKeyboardFrame = { [weak coordinator] overlap, container, duration in
            withAnimation(.easeOut(duration: duration)) {
                coordinator?.updateKeyboardOverlap(overlap, container: container)
            }
        }
        for bar in host.bars {
            bar.onModifier = { [weak coordinator] in coordinator?.toggleKeyboardModifier($0) }
            bar.onMovePicture = { [weak coordinator] in
                withAnimation(.easeInOut(duration: 0.2)) { coordinator?.toggleKeyboardPicturePosition() }
            }
        }
        return host
    }

    func updateUIView(_ host: NativeStreamKeyboardHost, context: Context) {
        let field = host.field
        for bar in host.bars {
            bar.onClear = { [weak field] in
                field?.forgetTypedText()
                onClear()
            }
            bar.update(modifiers: modifiers, coversPicture: coversPicture, keyboardPresented: presented)
        }
        host.barTop = barTop
        field.wantsKeyboard = presented
    }
}

/// Holds the hidden field, and a key bar of its own for when the one on the keyboard will not do:
/// on a half-open iPhone, iOS keeps that one above the fold and the keyboard below it.
final class NativeStreamKeyboardHost: UIView {
    let field = NativeStreamKeyboardTextField()
    private let bar = NativeStreamKeyBar()
    var bars: [NativeStreamKeyBar] { [field.bar, bar] }

    /// Where the key bar goes in this view, or nil to have it on the keyboard.
    var barTop: CGFloat? {
        didSet {
            guard barTop != oldValue else { return }
            setNeedsLayout()
            guard (barTop == nil) != (oldValue == nil) else { return }
            if barTop == nil { bar.removeFromSuperview() } else { addSubview(bar) }
            // iOS can leave the old bar on the keyboard when this happens during a rotation.
            field.bar.isHidden = barTop != nil
            field.inputAccessoryView = barTop == nil ? field.bar : nil
            field.reloadInputViews()
        }
    }

    init() {
        super.init(frame: .zero)
        field.frame = CGRect(x: 0, y: 0, width: 1, height: 1)
        addSubview(field)
        bars.forEach(field.connect)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override func layoutSubviews() {
        super.layoutSubviews()
        if let barTop { bar.frame = CGRect(x: 0, y: barTop, width: bounds.width, height: NativeStreamKeyBar.height) }
    }

    /// Only the key bar takes touches; the game is behind the rest.
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return hit?.isDescendant(of: bar) == true ? hit : nil
    }
}

/// A field nobody sees. The iOS keyboard edits it as it would any other, so swipe typing,
/// dictation, emoji and every language work, and each edit is repeated in the game.
final class NativeStreamKeyboardTextField: UITextField, UITextFieldDelegate {
    weak var inputBridge: NativeStreamInputBridge?
    var onEdit: (_ deleted: Int, _ inserted: String) -> Void = { _, _ in }
    var onKey: (UInt16) -> Void = { _ in }
    var onHoldKey: (_ virtualKey: UInt16, _ down: Bool) -> Void = { _, _ in }
    var onPresent: () -> Void = {}
    var onDismissed: () -> Void = {}
    /// How much of the window the docked keyboard covers, the window's size, and how long the
    /// keyboard takes to get there.
    var onKeyboardFrame: (CGFloat, CGSize, TimeInterval) -> Void = { _, _, _ in }
    let bar = NativeStreamKeyBar()

    /// The field always starts with a space the player never typed. The delete key repeats only
    /// while there is something to delete, and the game may hold text this field never saw.
    private static let padding = " "

    /// The field's text as last repeated in the game.
    private var typed = padding

    var wantsKeyboard = false {
        didSet {
            isAccessibilityElement = wantsKeyboard
            if wantsKeyboard != oldValue { scheduleFocus() }
        }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        text = Self.padding
        isAccessibilityElement = false
        delegate = self
        autocapitalizationType = .none
        autocorrectionType = .no
        spellCheckingType = .no
        smartQuotesType = .no
        smartDashesType = .no
        smartInsertDeleteType = .no
        keyboardAppearance = .dark
        textColor = .clear
        tintColor = .clear
        accessibilityLabel = String(localized: "Text to type into stream")
        inputAccessoryView = bar
        inputAssistantItem.leadingBarButtonGroups = []
        inputAssistantItem.trailingBarButtonGroups = []
        addTarget(self, action: #selector(textChanged), for: .editingChanged)
        for name in [UIResponder.keyboardWillChangeFrameNotification, UIResponder.keyboardWillHideNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(keyboardMoved(_:)), name: name, object: nil)
        }
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    private var bars: [NativeStreamKeyBar] = []

    /// Has a key bar act on this field and its keyboard.
    func connect(_ bar: NativeStreamKeyBar) {
        bars.append(bar)
        bar.onHoldKey = { [weak self] key, down in
            if down { self?.forgetTypedText() }
            self?.onHoldKey(key, down)
        }
        bar.onToggleKeyboard = { [weak self] in
            guard let self else { return }
            if self.wantsKeyboard { self.resignFirstResponder() } else { self.onPresent() }
        }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { scheduleFocus() }
    }

    /// Not from inside the SwiftUI update that asks for it or puts this view in place.
    private func scheduleFocus() {
        DispatchQueue.main.async { [weak self] in self?.syncFocus() }
    }

    private func syncFocus() {
        guard window != nil, wantsKeyboard != isFirstResponder else { return }
        if !wantsKeyboard {
            resignFirstResponder()
        } else if !becomeFirstResponder() {
            onDismissed()
        }
    }

    /// The game's cursor moved, so nothing typed before can be taken back from here.
    func forgetTypedText() {
        text = Self.padding
        typed = Self.padding
    }

    @objc private func textChanged() {
        // Text still being composed, as in Japanese, reaches the game once it is chosen.
        guard markedTextRange == nil else { return }
        let now = text ?? ""
        let edit = NativeStreamLiveKeyboard.edit(from: typed, to: now)
        typed = now
        if edit.deleted > 0 || !edit.inserted.isEmpty {
            bars.forEach { $0.holdTouchedModifiers() }
            onEdit(edit.deleted, edit.inserted)
        }
        // After a space there is nothing left for iOS to change: two quick spaces are two presses
        // of the space key in a game, not a full stop.
        if !now.hasPrefix(Self.padding) || edit == (0, " ") { forgetTypedText() }
    }

    // MARK: UITextFieldDelegate

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        forgetTypedText()
        bars.forEach { $0.holdTouchedModifiers() }
        onKey(NativeStreamLiveKeyboard.enter)
        return false
    }

    /// Edits are repeated in the game as typing at the end, so the cursor stays there.
    func textFieldDidChangeSelection(_ textField: UITextField) {
        guard markedTextRange == nil, let selection = selectedTextRange,
              compare(selection.end, to: endOfDocument) != .orderedSame || !selection.isEmpty else { return }
        selectedTextRange = textRange(from: endOfDocument, to: endOfDocument)
    }

    func textFieldDidEndEditing(_ textField: UITextField) {
        forgetTypedText()
        guard wantsKeyboard else { return }
        DispatchQueue.main.async { [weak self] in
            guard let self, !self.isFirstResponder else { return }
            self.onDismissed()
        }
    }

    // MARK: Hardware keys

    // They go to the game as key presses, as they do without this field, and never as text too.
    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        if inputBridge?.forwardPresses(presses, pressed: true) != true { super.pressesBegan(presses, with: event) }
    }

    override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        if inputBridge?.forwardPresses(presses, pressed: false) != true { super.pressesEnded(presses, with: event) }
    }

    override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        _ = inputBridge?.forwardPresses(presses, pressed: false)
        super.pressesCancelled(presses, with: event)
    }

    // MARK: Out of sight

    override func caretRect(for position: UITextPosition) -> CGRect { .zero }
    override func selectionRects(for range: UITextRange) -> [UITextSelectionRect] { [] }
    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool { false }

    // MARK: Keyboard frame

    @objc private func keyboardMoved(_ notification: Notification) {
        guard let window, let info = notification.userInfo else { return }
        var overlap: CGFloat = 0
        if notification.name != UIResponder.keyboardWillHideNotification, wantsKeyboard,
           let end = info[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect, !end.isEmpty {
            let frame = window.convert(end, from: window.screen.coordinateSpace)
            // A floating iPad keyboard covers no edge; the player moves it out of the way.
            if frame.maxY >= window.bounds.maxY - 1 { overlap = max(0, window.bounds.maxY - frame.minY) }
        }
        let duration = info[UIResponder.keyboardAnimationDurationUserInfoKey] as? TimeInterval ?? 0.25
        onKeyboardFrame(overlap, window.bounds.size, duration)
    }
}

/// The keys the iOS keyboard lacks, in a row on top of it. They stay down as long as they are held.
final class NativeStreamKeyBar: UIInputView, UIInputViewAudioFeedback {
    static let height: CGFloat = 52
    /// A shorter touch on a modifier is a tap, which holds it for the next key instead.
    private static let modifierHoldDelay: TimeInterval = 0.25

    var onHoldKey: (_ virtualKey: UInt16, _ down: Bool) -> Void = { _, _ in }
    var onModifier: (NativeStreamKeyModifier) -> Void = { _ in }
    var onClear: () -> Void = {}
    var onMovePicture: () -> Void = {}
    var onToggleKeyboard: () -> Void = {}

    var enableInputClicksWhenVisible: Bool { true }

    private var modifierButtons: [NativeStreamKeyModifier: UIButton] = [:]
    private var modifiers: Set<NativeStreamKeyModifier> = []
    private var heldKeys: Set<UInt16> = []
    /// Modifiers touched too briefly so far to tell a tap from a hold.
    private var touchedModifiers: [UInt16: DispatchWorkItem] = [:]
    private let keys = UIStackView()
    private let arrows = UIStackView()
    private let row = UIStackView()
    private lazy var keyboardButton = button(symbol: "keyboard", label: String(localized: "Keyboard")) { [weak self] in
        self?.onToggleKeyboard()
    }
    private lazy var pictureButton = button(symbol: "arrow.up.and.down", label: String(localized: "Move picture")) { [weak self] in
        self?.onMovePicture()
    }

    init() {
        super.init(frame: CGRect(x: 0, y: 0, width: 320, height: Self.height), inputViewStyle: .keyboard)
        overrideUserInterfaceStyle = .dark

        let arrowKeys = [
            key(symbol: "arrow.left", 0x25, String(localized: "Left arrow")), key(symbol: "arrow.up", 0x26, String(localized: "Up arrow")),
            key(symbol: "arrow.down", 0x28, String(localized: "Down arrow")), key(symbol: "arrow.right", 0x27, String(localized: "Right arrow"))
        ]
        arrowKeys.forEach(arrows.addArrangedSubview)
        ([
            key("esc", 0x1b, String(localized: "Escape")), key("tab", 0x09, String(localized: "Tab")),
            modifier("ctrl", .ctrl, String(localized: "Control")), modifier("alt", .alt, String(localized: "Alt")),
            modifier("shift", .shift, String(localized: "Shift")),
            arrows,
            button(title: String(localized: "Clear"), label: String(localized: "Clear")) { [weak self] in self?.onClear() }
        ] + (1...12).map { key("F\($0)", 0x6f + UInt16($0), "F\($0)") }).forEach(keys.addArrangedSubview)
        [keys, arrows, row].forEach { $0.spacing = 6 }
        let scroll = UIScrollView()
        scroll.showsHorizontalScrollIndicator = false
        scroll.addSubview(keys)

        [scroll, pictureButton, keyboardButton].forEach(row.addArrangedSubview)
        row.translatesAutoresizingMaskIntoConstraints = false
        keys.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: safeAreaLayoutGuide.leadingAnchor, constant: 8),
            row.trailingAnchor.constraint(equalTo: safeAreaLayoutGuide.trailingAnchor, constant: -8),
            row.topAnchor.constraint(equalTo: topAnchor, constant: 4),
            row.heightAnchor.constraint(equalToConstant: 44),
            keys.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
            keys.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
            keys.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            keys.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            keys.heightAnchor.constraint(equalTo: scroll.frameLayoutGuide.heightAnchor)
        ])
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    func update(modifiers: Set<NativeStreamKeyModifier>, coversPicture: Bool, keyboardPresented: Bool) {
        self.modifiers = modifiers
        showModifiers()
        if pictureButton.isHidden == coversPicture { pictureButton.isHidden = !coversPicture }
        keyboardButton.configuration?.image = UIImage(systemName: keyboardPresented ? "keyboard.chevron.compact.down" : "keyboard")
        keyboardButton.accessibilityLabel = keyboardPresented ? String(localized: "Hide keyboard") : String(localized: "Keyboard")
    }

    /// With room to spare the arrows stay out of the scrolling part, which holds a touch back for
    /// a moment to see whether it is a swipe.
    override func layoutSubviews() {
        let pinned = bounds.width >= 600
        if pinned != (arrows.superview === row) {
            releaseKeys()
            // Moved straight over, the old stack view would keep laying out around it.
            arrows.removeFromSuperview()
            if pinned { row.insertArrangedSubview(arrows, at: 1) } else { keys.insertArrangedSubview(arrows, at: 5) }
        }
        super.layoutSubviews()
    }

    override func willMove(toWindow newWindow: UIWindow?) {
        super.willMove(toWindow: newWindow)
        if newWindow == nil { releaseKeys() }
    }

    private func setKey(_ virtualKey: UInt16, down: Bool) {
        guard down != heldKeys.contains(virtualKey) else { return }
        if down { heldKeys.insert(virtualKey) } else { heldKeys.remove(virtualKey) }
        onHoldKey(virtualKey, down)
        showModifiers()
    }

    /// Another key is being pressed, so the modifiers under a finger are held for it, not tapped.
    func holdTouchedModifiers() {
        for (modifier, hold) in touchedModifiers {
            hold.cancel()
            touchedModifiers[modifier] = nil
            setKey(modifier, down: true)
        }
    }

    private func releaseKeys() {
        touchedModifiers.values.forEach { $0.cancel() }
        touchedModifiers = [:]
        heldKeys.forEach { setKey($0, down: false) }
    }

    private func showModifiers() {
        for (modifier, button) in modifierButtons {
            button.isSelected = modifiers.contains(modifier) || heldKeys.contains(modifier.virtualKey)
        }
    }

    private func key(_ title: String? = nil, symbol: String? = nil, _ virtualKey: UInt16, _ label: String) -> UIButton {
        let button = button(title: title, symbol: symbol, label: label)
        button.addAction(UIAction { [weak self] _ in
            UIDevice.current.playInputClick()
            self?.holdTouchedModifiers()
            self?.setKey(virtualKey, down: true)
        }, for: .touchDown)
        button.addAction(UIAction { [weak self] _ in self?.setKey(virtualKey, down: false) },
                         for: [.touchUpInside, .touchUpOutside, .touchCancel])
        return button
    }

    /// Tapped, a modifier waits for the next key. Held, it is down in the game until let go.
    private func modifier(_ title: String, _ modifier: NativeStreamKeyModifier, _ label: String) -> UIButton {
        let button = button(title: title, label: label)
        button.addAction(UIAction { [weak self] _ in
            UIDevice.current.playInputClick()
            let hold = DispatchWorkItem {
                self?.touchedModifiers[modifier.virtualKey] = nil
                self?.setKey(modifier.virtualKey, down: true)
            }
            self?.touchedModifiers[modifier.virtualKey] = hold
            DispatchQueue.main.asyncAfter(deadline: .now() + Self.modifierHoldDelay, execute: hold)
        }, for: .touchDown)
        button.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            if let tap = self.touchedModifiers.removeValue(forKey: modifier.virtualKey) {
                tap.cancel()
                self.onModifier(modifier)
            } else {
                self.setKey(modifier.virtualKey, down: false)
            }
        }, for: .touchUpInside)
        button.addAction(UIAction { [weak self] _ in
            self?.touchedModifiers.removeValue(forKey: modifier.virtualKey)?.cancel()
            self?.setKey(modifier.virtualKey, down: false)
        }, for: [.touchUpOutside, .touchCancel])
        modifierButtons[modifier] = button
        return button
    }

    private func button(title: String? = nil, symbol: String? = nil, label: String,
                        action: (() -> Void)? = nil) -> UIButton {
        var configuration = UIButton.Configuration.filled()
        configuration.title = title
        configuration.image = symbol.flatMap { UIImage(systemName: $0) }
        configuration.preferredSymbolConfigurationForImage = UIImage.SymbolConfiguration(pointSize: 15, weight: .semibold)
        configuration.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 12, bottom: 0, trailing: 12)
        configuration.background.cornerRadius = 8
        configuration.background.backgroundInsets = NSDirectionalEdgeInsets(top: 3, leading: 0, bottom: 3, trailing: 0)
        let button = UIButton(configuration: configuration, primaryAction: action.map { action in
            UIAction { _ in
                UIDevice.current.playInputClick()
                action()
            }
        })
        button.configurationUpdateHandler = { button in
            // Nearly opaque: the bar has no backing of its own, and the game behind can be any colour.
            let on = button.isSelected
            button.configuration?.baseForegroundColor = on ? .black : .white
            button.configuration?.background.backgroundColor = UIColor(white: on ? 0.95 : button.isHighlighted ? 0.45 : 0.2, alpha: 0.92)
        }
        button.accessibilityLabel = label
        button.widthAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
        button.setContentCompressionResistancePriority(.required, for: .horizontal)
        button.setContentHuggingPriority(.required, for: .horizontal)
        return button
    }
}
#endif
