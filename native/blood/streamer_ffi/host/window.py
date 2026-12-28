"""A session shown in the window of the separate `opennow-streamer` program, driven from an X server.

Usage: window.py PROGRAM PEER_PROGRAM CERTIFICATE KEY SCENARIO, under xvfb-run. SCENARIO is `window-webrtc`, `window-nvst` or
`window-homeless`, where the window should lie inside a shell's window that nobody named. Prints what the shell, the seat
and the X server saw, like seat.py.
"""
import ctypes
import json
import os
import re
import struct
import subprocess
import tempfile
import threading
import time

import seat
import video
import webrtc_seat

# Long enough for every step below. The pictures stop when the streamer does.
PICTURES = 1800
F8, KEY_A = 0xFFC5, 0x61


class Program(seat.Shell):
    """The program in place of the library: a command, an answer or an event on each line."""

    def __init__(self):
        self.changed = threading.Condition()
        self.answers, self.events = [], []
        environment = dict(os.environ, SDL_VIDEODRIVER="x11", OPENNOW_NATIVE_INPUT_OWNER="native", OPENNOW_STREAMER_LOG_FILE=os.environ["SEAT_LOG"])
        if seat.SCENARIO != "window-homeless":
            environment["OPENNOW_NATIVE_EXTERNAL_RENDERER"] = "1"
        self.process = subprocess.Popen([seat.LIBRARY], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=environment)
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.process.stdout:
            value = json.loads(line)
            with self.changed:
                (self.answers if "id" in value else self.events).append(value)
                self.changed.notify_all()

    def send(self, command):
        self.process.stdin.write(json.dumps(command) + "\n")
        self.process.stdin.flush()

    def destroy(self):
        self.process.stdin.close()
        return self.process.wait(10)


class Attributes(ctypes.Structure):
    _fields_ = [(name, ctypes.c_int) for name in ("x", "y", "width", "height", "border", "depth")] + [("visual", ctypes.c_void_p), ("root", ctypes.c_ulong)] + [
        (name, ctypes.c_int) for name in ("kind", "bit_gravity", "win_gravity", "backing_store")] + [("planes", ctypes.c_ulong), ("pixel", ctypes.c_ulong), ("save_under", ctypes.c_int),
        ("colormap", ctypes.c_ulong), ("installed", ctypes.c_int), ("map_state", ctypes.c_int), ("rest", ctypes.c_long * 8)]


class Desktop:
    """Another client of the X server, which looks at the streamer's window and presses keys."""

    def __init__(self):
        self.x, self.test = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
        self.x.XOpenDisplay.restype = ctypes.c_void_p
        self.x.XDefaultRootWindow.restype = ctypes.c_ulong
        self.display = ctypes.c_void_p(self.x.XOpenDisplay(None))
        assert self.display, "no X server"
        # A window may go between finding it and asking about it.
        self.ignore = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)(lambda _display, _error: 0)
        self.x.XSetErrorHandler(self.ignore)
        self.root = ctypes.c_ulong(self.x.XDefaultRootWindow(self.display))

    def windows(self):
        """The streamer's windows that show, each with its place."""
        root, parent, children, count = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.POINTER(ctypes.c_ulong)(), ctypes.c_uint()
        self.x.XQueryTree(self.display, self.root, ctypes.byref(root), ctypes.byref(parent), ctypes.byref(children), ctypes.byref(count))
        out = []
        for window in children[:count.value]:
            name, seen = ctypes.c_char_p(), Attributes()
            if self.x.XFetchName(self.display, ctypes.c_ulong(window), ctypes.byref(name)) and name.value == b"OpenNOW Stream":
                if self.x.XGetWindowAttributes(self.display, ctypes.c_ulong(window), ctypes.byref(seen)) and seen.map_state == 2:
                    out.append((window, [seen.x, seen.y, seen.width, seen.height]))
        return out

    def place(self, wanted, seconds=10):
        """Where the window is, as soon as that is `wanted`, or None without one."""
        return until(lambda: next((place for _, place in self.windows()), None), wanted, seconds)

    def focus(self):
        for window, _ in self.windows():
            self.x.XSetInputFocus(self.display, ctypes.c_ulong(window), 1, ctypes.c_ulong(0))
        self.x.XSync(self.display, 0)

    def press(self, symbol):
        code = self.x.XKeysymToKeycode(self.display, ctypes.c_ulong(symbol))
        for pressed in (1, 0):
            self.test.XTestFakeKeyEvent(self.display, code, pressed, ctypes.c_ulong(0))
        self.x.XSync(self.display, 0)

    def mouse_taken(self, wanted, seconds=5):
        """Whether another client holds the mouse, which is how the window locks it."""
        def taken():
            nothing = ctypes.c_ulong(0)
            if self.x.XGrabPointer(self.display, self.root, 0, 0, 1, 1, nothing, nothing, nothing) == 1:
                return True
            self.x.XUngrabPointer(self.display, nothing)
            self.x.XSync(self.display, 0)
            return False
        return until(taken, wanted, seconds)

    def picture(self, seconds=10):
        """Whether the window shows the moving test picture: many colours, and others a moment later."""
        def shot():
            x, y, width, height = self.windows()[0][1]
            return subprocess.run(["ffmpeg", "-v", "error", "-f", "x11grab", "-draw_mouse", "0", "-video_size", f"{width}x{height}", "-i", f"{os.environ['DISPLAY']}+{x},{y}",
                                   "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], stdout=subprocess.PIPE, check=True).stdout
        def moves():
            first, second = shot(), shot()
            return first != second and len({first[at:at + 3] for at in range(0, len(first), 3)}) > 50
        return until(moves, True, seconds)


def until(look, wanted, seconds):
    deadline = time.monotonic() + seconds
    while (found := look()) != wanted and time.monotonic() < deadline:
        time.sleep(0.02)
    return found


def surface(x, y, width, height, visible=True):
    rect = {"x": x, "y": y, "width": width, "height": height}
    return {"rect": rect, "screenRect": rect, "visible": visible, "deviceScaleFactor": 1}


def use(shell, desktop, keys, seen):
    """What a player does with the window. `keys` counts the times that A went down or up at the seat."""
    seen["opens where it was told"] = desktop.place([10, 20, 640, 360])
    seen["shows the picture"] = desktop.picture()
    # Without a window manager, nobody else gives it the keyboard.
    desktop.focus()
    seen["mouse locked at first"] = desktop.mouse_taken(False)
    desktop.press(F8)
    seen["mouse locked by F8"] = desktop.mouse_taken(True)
    seen["F8 at the seat"] = keys()
    desktop.press(KEY_A)
    seen["A at the seat"] = until(keys, 2, 5)
    desktop.press(F8)
    seen["mouse locked after F8 again"] = desktop.mouse_taken(False)
    desktop.press(F8)
    seen["mouse locked by a third F8"] = desktop.mouse_taken(True)
    seen["move"] = shell.ask("move", type="surface", surface=surface(100, 60, 800, 450))
    seen["moved"] = desktop.place([100, 60, 800, 450])
    seen["shows the picture there"] = desktop.picture()
    seen["hide"] = shell.ask("hide", type="surface", surface=surface(100, 60, 800, 450, False))
    seen["hidden"] = desktop.place(None)
    seen["mouse while hidden"] = desktop.mouse_taken(False)
    seen["show"] = shell.ask("show", type="surface", surface=surface(30, 40, 640, 360))
    seen["shown"] = desktop.place([30, 40, 640, 360])
    seen["shows the picture again"] = desktop.picture()


def over_webrtc(shell, seen, units, folder, meanwhile):
    path = os.path.join(folder, "pictures")
    with open(path, "wb") as out:
        for unit in units:
            out.write(struct.pack(">I", len(unit)) + unit)
    peer = webrtc_seat.Peer()
    server = webrtc_seat.SignalingSeat(peer)
    context = {"session": {"sessionId": "seat-session-id", "serverIp": "127.0.0.1", "signalingUrl": f"wss://127.0.0.1:{server.port}/nvst/", "iceServers": [],
                           "mediaConnectionInfo": {"ip": webrtc_seat.HOST, "port": int(peer.port), "usage": 15}},
               "settings": {"transportMode": "webrtc", "codec": "H264", "resolution": "1920x1080", "fps": 60, "nativeVideoBackend": "software"}, "shortcuts": {}}
    seen["start"] = shell.ask("start", type="start", context=context)
    if seen["start"]["type"] == "ok":
        shell.wait(lambda: any(e["type"] == "input-ready" for e in shell.events), 10)
        peer.tell("PLAY " + path)
        meanwhile(lambda: sum(re.search("220[34]0000000041", line) is not None for line in list(peer.lines)))
        seen["stop"] = shell.ask("stop", type="stop", reason="done")
    peer.end()


def over_nvst(shell, seen, units, _folder, meanwhile):
    bound = shell.ask("bind", type="nvst-bind")
    peer = seat.MediaPeer(bound)
    pictures = video.Video(seat.HOST)
    server = seat.Seat(peer.fingerprint, pictures.port)
    media = {"ip": seat.HOST, "port": seat.MEDIA_PORT, "usage": 17}
    context = {"session": {"sessionId": "seat-session-id", "serverIp": "127.0.0.1", "iceServers": [], "rtspsEndpoints": [f"rtsps://127.0.0.1:{server.port}"], "mediaConnectionInfo": media,
                           "connectionInfo": [media], "networkTest": {"measuredDatagramBytes": 1300}},
               "settings": {"transportMode": "nvst", "codec": "H264", "resolution": "1920x1080", "fps": 60, "nativeVideoBackend": "software", "microphoneMode": "disabled"}, "shortcuts": {}}
    seen["start"] = shell.ask("start", type="start", context=context)
    if seen["start"]["type"] == "ok":
        shell.wait(lambda: any(e["type"] == "input-ready" for e in shell.events), 10)
        threading.Thread(target=pictures.play, args=(units,), daemon=True).start()
        meanwhile(lambda: sum(re.match(r"DATA \S+ 060230000000002c0e00000000000012", line) is not None for line in list(peer.lines)))
        seen["stop"] = shell.ask("stop", type="stop", reason="done")
        seen["unbind"] = shell.ask("unbind", type="nvst-unbind")
    peer.end()


def main():
    desktop, seen = Desktop(), {}
    units = video.pictures(PICTURES)
    shell = Program()
    seen["surface before the session"] = shell.ask("early", type="surface", surface=surface(10, 20, 640, 360, seat.SCENARIO != "window-homeless"))
    seen["windows before the session"] = len(desktop.windows())
    if seat.SCENARIO == "window-homeless":
        def meanwhile(_keys):
            seen["surface without a parent"] = shell.ask("orphan", type="surface", surface=surface(10, 20, 640, 360))
            seen["windows"] = len(desktop.windows())
    else:
        def meanwhile(keys):
            use(shell, desktop, keys, seen)
    with tempfile.TemporaryDirectory() as folder:
        (over_nvst if seat.SCENARIO == "window-nvst" else over_webrtc)(shell, seen, units, folder, meanwhile)
    seen["window after the session"] = desktop.place(None)
    seen["mouse after the session"] = desktop.mouse_taken(False)
    seen["surface after the session"] = shell.ask("late", type="surface", surface=surface(50, 60, 640, 360))
    seen["exit code"] = shell.destroy()
    seen["errors and shortcuts"] = [e for e in shell.events if e["type"] in ("error", "shortcut")]
    print(json.dumps(seen, indent=1, sort_keys=True))


main()
