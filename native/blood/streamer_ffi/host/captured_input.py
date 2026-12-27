"""Plays on a stand-in seat with a real Windows mouse and keyboard, and checks what the server receives.

Usage: captured_input.py LIBRARY PEER_PROGRAM CERTIFICATE KEY plays

SendInput moves, clicks, turns the wheel and types; Windows brings that to the library's Raw Input window and to a window
here, which does what Qt's stream item does: it sends the keys, and the buttons while the pointer is free. The expected
list is what OpenNOW 1.0.8 sends, so run this on its library as well. captured_input.sh does both.
"""
import ctypes
import ctypes.wintypes as w
import os
import sys
import threading
import time
import traceback

import seat

LEFT, MIDDLE, RIGHT, BACK, FORWARD = 1, 2, 3, 4, 5
BUTTONS = {LEFT: (0x02, 0x04, 0), MIDDLE: (0x20, 0x40, 0), RIGHT: (0x08, 0x10, 0), BACK: (0x80, 0x100, 1), FORWARD: (0x80, 0x100, 2)}
NAMES = {3: "key down", 4: "key up", 5: "at", 7: "moved", 8: "button down", 9: "button up", 10: "wheel", 25: "mouse settings"}
MOTION = ("at", "moved")

user32 = ctypes.WinDLL("user32", use_last_error=True)
Procedure = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
user32.DefWindowProcW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
user32.DefWindowProcW.restype = ctypes.c_ssize_t
user32.CreateWindowExW.argtypes = [w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD] + [ctypes.c_int] * 4 + [w.HWND, w.HMENU, w.HINSTANCE, w.LPVOID]
user32.CreateWindowExW.restype = w.HWND
user32.GetForegroundWindow.restype = user32.WindowFromPoint.restype = w.HWND
user32.WindowFromPoint.argtypes = [w.POINT]
user32.SetForegroundWindow.argtypes = [w.HWND]
user32.BringWindowToTop.argtypes = [w.HWND]
user32.GetWindowThreadProcessId.argtypes = [w.HWND, w.LPDWORD]
user32.GetClassNameW.argtypes = [w.HWND, w.LPWSTR, ctypes.c_int]
kernel32 = ctypes.WinDLL("kernel32")
user32.ShowWindow.argtypes = [w.HWND, ctypes.c_int]
user32.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]


class WindowClass(ctypes.Structure):
    _fields_ = [("style", w.UINT), ("procedure", Procedure), ("class_extra", ctypes.c_int), ("window_extra", ctypes.c_int), ("instance", w.HINSTANCE),
                ("icon", w.HANDLE), ("cursor", w.HANDLE), ("background", w.HANDLE), ("menu", w.LPCWSTR), ("name", w.LPCWSTR)]


class MouseInput(ctypes.Structure):
    _fields_ = [("x", w.LONG), ("y", w.LONG), ("data", w.DWORD), ("flags", w.DWORD), ("time", w.DWORD), ("extra", ctypes.c_size_t)]


class KeyInput(ctypes.Structure):
    _fields_ = [("key", w.WORD), ("scan", w.WORD), ("flags", w.DWORD), ("time", w.DWORD), ("extra", ctypes.c_size_t)]


class Input(ctypes.Structure):
    class Either(ctypes.Union):
        _fields_ = [("mouse", MouseInput), ("key", KeyInput)]
    _fields_ = [("kind", w.DWORD), ("either", Either)]


def inject(event):
    assert user32.SendInput(1, ctypes.byref(event), ctypes.sizeof(event)) == 1, ctypes.get_last_error()


def mouse(flags, data=0, x=0, y=0):
    inject(Input(0, Input.Either(mouse=MouseInput(x, y, data & 0xffffffff, flags, 0, 0))))


def press(button):
    mouse(BUTTONS[button][0], BUTTONS[button][2])


def let_go(button):
    mouse(BUTTONS[button][1], BUTTONS[button][2])


def key(code, down):
    inject(Input(1, Input.Either(key=KeyInput(code, user32.MapVirtualKeyW(code, 0), 0 if down else 2, 0, 0))))


def described(window):
    name = ctypes.create_unicode_buffer(200)
    user32.GetClassNameW(window, name, 200)
    return f"window {window} of class {name.value!r}"


# Windows of other programs that took the focus from the stream while it was played.
TAKEN_BY = []


class StreamWindow:
    """Two windows on a thread of their own: the stream's, which behaves like Qt's stream item, and another to lose the focus to."""

    KEYS, CLICKS = {0x100: True, 0x104: True, 0x101: False, 0x105: False}, {0x201: (LEFT, True), 0x202: (LEFT, False), 0x204: (RIGHT, True), 0x205: (RIGHT, False)}
    WM_ACTIVATE, WM_MOUSEMOVE, WM_RUN = 0x06, 0x200, 0x8001
    AT, OTHER_AT, SIZE = (100, 100), 600, (400, 300)

    def __init__(self, shell):
        self.shell, self.relative, self.raw, self.held, self.buttons, self.tasks = shell, False, False, set(), set(), []
        self.stream = self.other = None
        self.ready = threading.Event()
        library = shell.lib
        library.opennow_streamer_submit_mouse_button.argtypes = [ctypes.c_void_p, ctypes.c_uint8, ctypes.c_bool]
        library.opennow_streamer_submit_mouse_absolute.argtypes = [ctypes.c_void_p] + [ctypes.c_uint16] * 4
        threading.Thread(target=self.run, daemon=True).start()
        assert self.ready.wait(10)

    def run(self):
        self.procedure = Procedure(self.hear)
        window_class = WindowClass(procedure=self.procedure, name="OpenNOWCapturedInputTest")
        assert user32.RegisterClassW(ctypes.byref(window_class))
        create = lambda x: user32.CreateWindowExW(0x08, window_class.name, "stream", 0x80000000, x, self.AT[1], *self.SIZE, None, None, None, None)
        self.other, self.stream = create(self.OTHER_AT), create(self.AT[0])
        # Only now, because Windows says at once that a window became the active one.
        for window in (self.other, self.stream):
            user32.ShowWindow(window, 5)
        self.ready.set()
        message = w.MSG()
        while user32.GetMessageW(ctypes.byref(message), None, 0, 0) > 0:
            user32.TranslateMessage(ctypes.byref(message))
            user32.DispatchMessageW(ctypes.byref(message))

    def hear(self, window, message, wide, long):
        if message == self.WM_RUN:
            task, done = self.tasks.pop(0)
            task()
            done.set()
        elif window == self.stream and message == self.WM_ACTIVATE:
            self.capture(wide & 0xffff != 0)
            if not self.active and long != self.other:
                TAKEN_BY.append(described(user32.GetForegroundWindow()))
        elif window == self.stream and self.active and message in self.KEYS:
            pressed = self.KEYS[message]
            if pressed != (wide in self.held):
                self.held ^= {wide}
                self.shell.lib.opennow_streamer_submit_key(self.shell.handle, wide, 0, pressed)
            return 0
        elif window == self.stream and self.active and not self.raw and message in (*self.CLICKS, self.WM_MOUSEMOVE):
            self.shell.lib.opennow_streamer_submit_mouse_absolute(self.shell.handle, long & 0xffff, long >> 16 & 0xffff, *self.SIZE)
            if message in self.CLICKS:
                button, pressed = self.CLICKS[message]
                self.buttons ^= {button}
                self.shell.lib.opennow_streamer_submit_mouse_button(self.shell.handle, button, pressed)
            return 0
        elif 0x201 <= message <= 0x20E:
            return 0
        return user32.DefWindowProcW(window, message, wide, long)

    active = False

    def capture(self, active):
        if self.active and not active:
            for code in sorted(self.held):
                self.shell.lib.opennow_streamer_submit_key(self.shell.handle, code, 0, False)
            for button in sorted(self.buttons):
                self.shell.lib.opennow_streamer_submit_mouse_button(self.shell.handle, button, False)
            self.held, self.buttons = set(), set()
        raw = ctypes.c_bool()
        assert self.shell.lib.opennow_streamer_set_capture_active(self.shell.handle, active, self.relative, self.stream, ctypes.byref(raw)) == 0
        self.active, self.raw = active, raw.value

    def on_its_thread(self, task):
        done = threading.Event()
        self.tasks.append((task, done))
        user32.PostMessageW(self.stream, self.WM_RUN, 0, 0)
        assert done.wait(10)
        # Raw Input is registered again on the library's own thread.
        time.sleep(0.1)

    def set_relative(self, relative):
        """What Qt does when the server hides or shows its cursor."""
        def change():
            self.relative = relative
            self.capture(self.active)
        self.on_its_thread(change)
        assert self.raw == relative, f"Raw Input is {self.raw} with {described(user32.GetForegroundWindow())} in front"

    def focus(self, window):
        def take():
            front = user32.GetForegroundWindow()
            ours, theirs = kernel32.GetCurrentThreadId(), user32.GetWindowThreadProcessId(front, None)
            # Windows lets only the process that had the last input change this, or a thread that shares its input.
            shared = front not in (None, self.stream, self.other) and user32.AttachThreadInput(ours, theirs, True)
            user32.BringWindowToTop(window)
            user32.SetForegroundWindow(window)
            if shared:
                user32.AttachThreadInput(ours, theirs, False)

        left, top = (self.AT[0] if window == self.stream else self.OTHER_AT), self.AT[1]
        # Windows' own menus lie over every other window, even over one that has the focus.
        uncovered = lambda: user32.WindowFromPoint(w.POINT(left + 100, top + 100)) == window
        there = lambda: user32.GetForegroundWindow() == window and uncovered() and self.active == (window == self.stream)
        for attempt in range(10):
            self.on_its_thread(take)
            # Windows may open its own windows on a new CI machine, which take the focus a moment later.
            if all(there() and not time.sleep(0.1) for _ in range(10)):
                TAKEN_BY.clear()
                return
            # Near the left edge, which the Start menu leaves free. A click beside that menu closes it.
            user32.SetCursorPos(left + 50, top + 50)
            press(LEFT)
            let_go(LEFT)
            time.sleep(0.5)
        over = user32.WindowFromPoint(w.POINT(left + 100, top + 100))
        raise AssertionError(f"could not bring window {window} to the front: {described(user32.GetForegroundWindow())} is there, {described(over)} lies over it, capture is {self.active}")


def received(peer):
    """What reached the server, but for its times: [name, values...] and the times."""
    events, times = [], []
    for line in list(peer.lines):
        if not line.startswith("DATA "):
            continue
        data, at = bytes.fromhex(line.split()[2]), 0
        while at + 4 <= len(data):
            command, size = int.from_bytes(data[at:at + 2], "little"), int.from_bytes(data[at + 2:at + 4], "little")
            body, at = data[at + 4:at + 4 + size], at + 4 + size
            if command != 0x206 or len(body) < 18 or int.from_bytes(body[4:8], "little") != 14:
                continue
            name = NAMES.get(int.from_bytes(body[12:16], "little"))
            if name is None:
                continue
            number = lambda i: int.from_bytes(body[16 + i:18 + i], "big", signed=True)
            if name.startswith("key"):
                event = (name, number(0))
            elif name.startswith("button"):
                event = (name, body[16])
            elif name == "mouse settings":
                event = (name,)
            else:
                event = (name, number(0), number(2))
            events.append(event)
            times.append((name, int.from_bytes(body[-8:], "little")))
    return events, times


class Check:
    def __init__(self, peer):
        self.peer, self.seen, self.failed = peer, 0, 0

    def fresh(self):
        """The new events, once none has come for 0.3 seconds. Without video the session ends after a minute."""
        events, before = received(self.peer)[0], None
        while events != before:
            time.sleep(0.3)
            before, events = events, received(self.peer)[0]
        new, self.seen = [e for e in events[self.seen:] if e[0] != "mouse settings"], len(events)
        return new

    def expect(self, what, wanted, moved=None):
        """Movement travels on a channel of its own, so only its sum counts."""
        new = self.fresh()
        rest = [e for e in new if e[0] not in MOTION]
        sums = tuple(sum(e[i] for e in new if e[0] == "moved") for i in (1, 2))
        good = rest == wanted and (moved is None or sums == moved)
        self.failed += not good
        print(f"{'ok    ' if good else 'FAILED'} {what}: {len(rest)} events" + (f", moved {sums}" if moved else ""))
        if not good:
            print(f"       wanted {wanted}, moved {moved}\n       server got {rest}, moved {sums}")


def click(button):
    return [("button down", button), ("button up", button)]


def play(shell, peer):
    window = StreamWindow(shell)
    check = Check(peer)
    left, top = window.AT[0] + 100, window.AT[1] + 100
    user32.SetCursorPos(left, top)
    window.focus(window.stream)
    check.fresh()

    def tap(button):
        press(button)
        let_go(button)

    tap(LEFT)
    key(0x41, True)
    key(0x41, False)
    check.expect("a click and a key while the pointer is free", click(LEFT) + [("key down", 0x41), ("key up", 0x41)])

    window.set_relative(True)
    mouse(1, 0, 9, -4)
    check.expect("movement in the game", [], (9, -4))
    for button in BUTTONS:
        tap(button)
    check.expect("each button in the game", [e for b in BUTTONS for e in click(b)])
    for flags, delta in ((0x800, 120), (0x800, -120), (0x1000, 120), (0x1000, -120)):
        mouse(flags, delta)
    check.expect("the wheel in the game", [("wheel", 0, 120), ("wheel", 0, -120), ("wheel", 120, 0), ("wheel", -120, 0)])
    # Keys come through the window and buttons through Raw Input, so a pause keeps their order certain.
    steps = []
    for code in (0x57, 0x10, 0x20):
        key(code, True)
        steps.append(("key down", code))
    time.sleep(0.2)
    for button in (RIGHT, LEFT):
        press(button)
        steps.append(("button down", button))
    for _ in range(50):
        mouse(1, 0, 3, 2)
    mouse(0x800, 120)
    steps.append(("wheel", 0, 120))
    let_go(LEFT)
    let_go(RIGHT)
    steps += [("button up", LEFT), ("button up", RIGHT)]
    time.sleep(0.2)
    for code in (0x20, 0x57, 0x10):
        key(code, False)
        steps.append(("key up", code))
    check.expect("keys and buttons held at once while moving", steps, (150, 100))
    for _ in range(100):
        press(LEFT)
        mouse(1, 0, 1, 0)
        let_go(LEFT)
        time.sleep(0.002)
    check.expect("100 quick clicks while moving", click(LEFT) * 100, (100, 0))

    key(0x57, True)
    time.sleep(0.2)
    press(LEFT)
    press(BACK)
    check.expect("a key and two buttons go down", [("key down", 0x57), ("button down", LEFT), ("button down", BACK)])
    window.focus(window.other)
    new = check.fresh()
    good = sorted(new) == sorted([("key up", 0x57), ("button up", LEFT), ("button up", BACK)])
    check.failed += not good
    print(f"{'ok    ' if good else 'FAILED'} another window comes to the front: {new}")
    key(0x57, False)
    let_go(LEFT)
    let_go(BACK)
    # Over the other window, because a click brings a window to the front.
    user32.SetCursorPos(700, top)
    tap(RIGHT)
    mouse(1, 0, 5, 5)
    check.expect("input for the other window", [], (0, 0))
    user32.SetCursorPos(left, top)
    window.focus(window.stream)
    check.fresh()
    tap(LEFT)
    key(0x45, True)
    key(0x45, False)
    new = check.fresh()
    good = sorted(new) == sorted(click(LEFT) + [("key down", 0x45), ("key up", 0x45)])
    check.failed += not good
    print(f"{'ok    ' if good else 'FAILED'} back in the game: {new}")

    for relative in (False, True, False, True):
        window.set_relative(relative)
        user32.SetCursorPos(left, top)
        time.sleep(0.1)
        check.fresh()
        tap(LEFT)
        tap(RIGHT)
        check.expect(f"clicks after the pointer is {'captured' if relative else 'free'} again", click(LEFT) + click(RIGHT))

    _, times = received(peer)
    # The mouse settings go out ahead of input that already waits, under the time they are sent.
    in_order = [event for event in times if event[0] not in (*MOTION, "mouse settings")]
    wrong = [event for event in times if event[1] == 0] + [pair for pair in zip(in_order, in_order[1:]) if pair[1][1] - pair[0][1] <= -1000]
    check.failed += bool(wrong)
    print(f"{'FAILED' if wrong else 'ok    '} {len(times)} times, none missing and in order{f': {wrong}' if wrong else ''}")
    window.on_its_thread(lambda: window.capture(False))
    return check.failed


def main():
    os.add_dll_directory(os.path.dirname(os.path.abspath(seat.LIBRARY)))
    shell = seat.Shell()
    bound = shell.ask("bind", type="nvst-bind")
    assert bound["type"] == "nvst-bound", bound
    peer = seat.MediaPeer(bound)
    place = seat.Seat(peer.fingerprint, seat.MEDIA_PORT)
    media = {"ip": seat.HOST, "port": seat.MEDIA_PORT, "usage": 17}
    context = {"session": {"sessionId": "seat-session-id", "serverIp": "127.0.0.1", "iceServers": [], "rtspsEndpoints": [f"rtsps://127.0.0.1:{place.port}"],
                           "mediaConnectionInfo": media, "connectionInfo": [media], "networkTest": {"measuredDatagramBytes": 1300}},
               "settings": {"transportMode": "nvst", "codec": "H264", "resolution": "1920x1080", "fps": 60, "maxBitrateMbps": 50, "nativeVideoBackend": "auto",
                            "microphoneMode": "disabled"},
               "shortcuts": {}}
    started = shell.ask("start", type="start", context=context)
    failed = 1
    try:
        assert started and started["type"] == "ok", (started, place.requests)
        assert shell.wait(lambda: any(e["type"] == "input-ready" for e in shell.events), 10), "the session never took input"
        failed = play(shell, peer)
    finally:
        shell.ask("stop", type="stop", reason="done")
        shell.destroy()
        peer.end()
    print("RESULT", "failed" if failed else "passed")
    return 1 if failed else 0


if __name__ == "__main__":
    try:
        code = main()
    except BaseException:
        traceback.print_exc()
        code = 1
    if code and TAKEN_BY:
        print("The focus went to", *TAKEN_BY, "so this session proves nothing")
        code = 3
    sys.stdout.flush()
    sys.stderr.flush()
    # The windows' thread still waits for messages.
    os._exit(code)
