import Foundation

/// Types text into the game one Unicode scalar at a time, a frame apart.
///
/// The host types only the first character of a Unicode text packet (seen on an iPad: a pasted
/// line arrived as its first letter, and a single character always arrives), so every scalar
/// goes in a packet of its own. Back to back, several of those can land in one game frame, and a
/// game that reads typed text once a frame keeps only one of them; one 60 Hz frame apart, each
/// gets a frame to itself.
final class NativeStreamTextTypist {
    /// One frame at 60 fps (16.7 ms), the rate games commonly run their input and UI at. Slower
    /// only makes a paste take longer: the 2,000-character cap types in about 33 seconds.
    static let interval: TimeInterval = 1.0 / 60

    /// Calls `tick` every `interval` seconds until the returned closure cancels it.
    typealias Ticker = (_ interval: TimeInterval, _ tick: @escaping () -> Void) -> () -> Void

    /// A repeating timer on the main run loop, in the common modes, so typing goes on while a
    /// control is being dragged or scrolled.
    static let mainRunLoopTicker: Ticker = { interval, tick in
        let timer = Timer(timeInterval: interval, repeats: true) { _ in tick() }
        RunLoop.main.add(timer, forMode: .common)
        return { timer.invalidate() }
    }

    /// How many frames a key stays down, so a game that looks at its keys once a frame sees it.
    static let keyHoldFrames = 3

    private struct Item {
        enum Step {
            case text(Data)
            /// A key going down, with the packet that lets it go. Keys pressed together share a press.
            case keyDown(() -> Data, release: () -> Data, press: Int)
            case keyUp(press: Int)
            /// A frame in which nothing is sent, so the press before it is seen.
            case hold(press: Int)

            var press: Int? {
                switch self {
                case .text: return nil
                case .keyDown(_, _, let press), .keyUp(let press), .hold(let press): return press
                }
            }
        }
        let step: Step
        /// The last scalar of a character, so the character has been typed once it is sent.
        var endsCharacter = false
        var paste = false
    }

    private let ticker: Ticker
    private let send: (Data) -> Void
    private var queue: [Item] = []
    private var next = 0
    private var stopTicker: (() -> Void)?
    /// Lets go of each key that is down, in the order they went down.
    private var heldKeys: [(press: Int, release: () -> Data)] = []
    private var lastPress = 0

    /// Called once each character has been sent whole, with whether it came from a paste.
    var onCharacterSent: ((_ paste: Bool) -> Void)?

    init(ticker: @escaping Ticker = NativeStreamTextTypist.mainRunLoopTicker, send: @escaping (Data) -> Void) {
        self.ticker = ticker
        self.send = send
    }

    deinit { stopTicker?() }

    /// Packets still to be sent.
    var pendingPacketCount: Int { queue.count - next }

    /// Queues the text behind anything still being typed. A paste that replaces pending text
    /// takes the place of any paste still being typed, but not of stream-keyboard text, which
    /// the keyboard has already taken out of its field.
    /// The first scalar goes at once when nothing is being typed; the rest follow a frame apart.
    /// Text that replaces other text keeps its pace, so no two packets go within one frame.
    func type(_ batch: NativeStreamUnicodeInputBatch, paste: Bool, replacingPending: Bool) {
        if replacingPending {
            queue = queue[next...].filter { !$0.paste }
            next = 0
        }
        for character in batch.characters {
            for (index, packet) in character.enumerated() {
                queue.append(Item(step: .text(packet), endsCharacter: index == character.count - 1, paste: paste))
            }
        }
        start()
    }

    /// Presses keys together, behind anything still being typed: down in order, held for
    /// `keyHoldFrames`, up in reverse. Packets are made as they are sent, for their timestamps.
    func press(_ keys: [(down: () -> Data, up: () -> Data)]) {
        release(hold(keys))
    }

    /// Puts keys down together, behind anything still being typed, until `release` is called with
    /// the returned press. They stay down for `frames` even when that is at once.
    func hold(_ keys: [(down: () -> Data, up: () -> Data)], frames: Int = keyHoldFrames) -> Int {
        lastPress += 1
        queue += keys.map { Item(step: .keyDown($0.down, release: $0.up, press: lastPress)) }
        queue += Array(repeating: Item(step: .hold(press: lastPress)), count: frames)
        start()
        return lastPress
    }

    /// Lets a press go as soon as it has been down long enough, ahead of any text still being
    /// typed, or once every key already waiting has been pressed too.
    func release(_ press: Int, afterWaitingKeys: Bool = false) {
        let last = queue[next...].lastIndex { afterWaitingKeys ? $0.step.press != nil : $0.step.press == press }
        let keyUp = Item(step: .keyUp(press: press))
        if let last, case .hold(press) = queue[last].step {
            // Its last frame, in which it may go up.
            queue[last] = keyUp
        } else if let last {
            queue.insert(keyUp, at: last + 1)
        } else {
            letGo(press)
        }
    }

    private func letGo(_ press: Int) {
        let keys = heldKeys.filter { $0.press == press }
        heldKeys.removeAll { $0.press == press }
        for key in keys.reversed() { send(key.release()) }
    }

    private func start() {
        guard stopTicker == nil, pendingPacketCount > 0 else { return }
        sendNext()
        guard pendingPacketCount > 0 else { return }
        stopTicker = ticker(Self.interval) { [weak self] in self?.sendNext() }
    }

    /// Drops whatever has not been sent yet, and lets go of any key still down.
    func cancel() {
        drain().forEach(send)
    }

    /// Drops whatever has not been sent yet, and returns what lets go of the keys still down.
    func drain() -> [Data] {
        finish()
        defer { heldKeys.removeAll() }
        return heldKeys.reversed().map { $0.release() }
    }

    private func finish() {
        stopTicker?()
        stopTicker = nil
        queue.removeAll()
        next = 0
    }

    private func sendNext() {
        guard next < queue.count else {
            finish()
            return
        }
        let item = queue[next]
        next += 1
        switch item.step {
        case .text(let packet): send(packet)
        case .keyDown(let packet, let release, let press):
            heldKeys.append((press, release))
            send(packet())
        case .keyUp(let press): letGo(press)
        case .hold: break
        }
        if item.endsCharacter { onCharacterSent?(item.paste) }
        if next == queue.count { finish() }
    }
}
