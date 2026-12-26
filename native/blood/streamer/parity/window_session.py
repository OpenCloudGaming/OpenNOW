"""A whole session in the window of the `opennow-streamer` program, on a stand-in seat, on an X server or a Mac.

Usage: window_session.py PROGRAM PEER_PROGRAM CERTIFICATE KEY SCENARIO SCREENSHOT. window_session.sh runs a Rust and a Blood
program and compares them. The seat and its video come from streamer_ffi/host. Prints what the seat, its media peer
and the shell saw, and writes the screen with the stream's last picture as raw RGB.
"""
import ctypes
import json
import os
import re
import subprocess
import sys
import threading
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../streamer_ffi/host"))
import seat  # noqa: E402
import video  # noqa: E402

SCREENSHOT = sys.argv[6]
WINDOW = {"x": 40, "y": 60, "width": 960, "height": 540}
MOVED = {**WINDOW, "x": 200, "y": 120}


class Program(seat.Shell):
    """The shell's side of the program: a JSON message on each line."""

    def __init__(self):
        self.changed = threading.Condition()
        self.answers, self.events = [], []
        self.process = subprocess.Popen([seat.LIBRARY], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()

    def read(self):
        for line in self.process.stdout:
            value = json.loads(line)
            with self.changed:
                (self.answers if "id" in value else self.events).append(value)
                self.changed.notify_all()

    def send(self, command):
        self.process.stdin.write(json.dumps(command) + "\n")
        self.process.stdin.flush()

    def end(self):
        """The exit code after `shutdown`."""
        self.send({"id": "bye", "type": "shutdown"})
        self.process.stdin.close()
        try:
            return self.process.wait(10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            return "still running after ten seconds"


class Player:
    """Moves the X server's mouse and presses its keys."""

    def __init__(self):
        self.x, self.test = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
        self.x.XOpenDisplay.restype = ctypes.c_void_p
        self.x.XFlush.argtypes = [ctypes.c_void_p]
        self.x.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
        self.test.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
        self.test.XTestFakeRelativeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
        self.test.XTestFakeButtonEvent.argtypes = self.test.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
        self.display = self.x.XOpenDisplay(None)
        assert self.display, "no X server"

    def done(self):
        self.x.XFlush(self.display)
        time.sleep(0.08)

    def move(self, x, y):
        self.test.XTestFakeMotionEvent(self.display, -1, x, y, 0)
        self.done()

    def push(self, x, y):
        self.test.XTestFakeRelativeMotionEvent(self.display, x, y, 0)
        self.done()

    def click(self, button):
        for pressed in (1, 0):
            self.test.XTestFakeButtonEvent(self.display, button, pressed, 0)
            self.done()

    def press(self, *symbols):
        codes = [self.x.XKeysymToKeycode(self.display, symbol) for symbol in symbols]
        for code, pressed in [(c, 1) for c in codes] + [(c, 0) for c in reversed(codes)]:
            self.test.XTestFakeKeyEvent(self.display, code, pressed, 0)
            self.done()


def screen():
    size = os.environ["SCREEN_SIZE"]
    return subprocess.run(["ffmpeg", "-v", "error", "-f", "x11grab", "-draw_mouse", "0", "-video_size", size, "-i", os.environ["DISPLAY"], "-frames:v", "1",
                           "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], stdout=subprocess.PIPE, check=True).stdout


if sys.platform == "darwin":
    from mac_desktop import Player, screen, main_thread_has_window  # noqa: F811


def bright(place):
    """How much of `place` on the screen is not black."""
    width = int(os.environ["SCREEN_SIZE"].split("x")[0])
    pixels, seen, looked = screen(), 0, 0
    for y in range(place["y"] + 5, place["y"] + place["height"], 40):
        for x in range(place["x"] + 5, place["x"] + place["width"], 40):
            at = (y * width + x) * 3
            looked += 1
            seen += max(pixels[at:at + 3]) > 40
    if 0.1 <= seen / looked <= 0.9:
        # Neither there nor gone, as when something else lies over it.
        with open(SCREENSHOT + ".unclear", "wb") as file:
            file.write(pixels)
    return seen / looked


def surface(place, visible=True):
    return {"rect": place, "screenRect": place, "visible": visible, "deviceScaleFactor": 1.0}


def input_at(peer):
    """The input messages the seat got, among reports about pictures and signs of life."""
    return [line.split()[2] for line in list(peer.lines) if re.match(r"DATA \S+ 0602", line)]


def use(program, player, peer, seen):
    """Plays with keys, buttons, wheel and mouse, and tells what arrived for each."""
    def arrived(what, act):
        before = len(input_at(peer))
        act()
        time.sleep(0.3)
        seen["input"][what] = [shape(m) for m in input_at(peer)[before:]]
    seen["input"] = {}
    player.move(WINDOW["x"] + 480, WINDOW["y"] + 270)
    player.click(1)
    time.sleep(0.3)
    arrived("the A key", lambda: player.press(0x61))
    arrived("Shift and F5", lambda: player.press(0xFFE1, 0xFFC2))
    arrived("Escape", lambda: player.press(0xFF1B))
    arrived("Ctrl and G, which is the shell's", lambda: player.press(0xFFE3, 0x67))
    arrived("the right button", lambda: player.click(3))
    arrived("the wheel", lambda: player.click(4))
    arrived("the mouse in a corner of the picture", lambda: player.move(WINDOW["x"] + 1, WINDOW["y"] + 1))
    arrived("the mouse in the middle", lambda: player.move(WINDOW["x"] + 480, WINDOW["y"] + 270))
    arrived("the server hiding its cursor", lambda: peer.tell("CURSOR 0"))
    arrived("the mouse while it is locked", lambda: player.push(12, -7))
    arrived("a button while it is locked", lambda: player.click(1))
    arrived("the server showing a cursor", lambda: peer.tell("CURSOR 2"))
    arrived("the mouse once it is free", lambda: player.move(WINDOW["x"] + 240, WINDOW["y"] + 135))


def shape(message):
    """A message without its time, which ends it: once for buttons and the wheel, twice for the others."""
    times = 32 if message[-32:-16] == message[-16:] else 16
    return message[:-times] + "+time" * (times // 16)


def main():
    assert bright({**WINDOW, "width": MOVED["x"] + MOVED["width"] - WINDOW["x"], "height": MOVED["y"] + MOVED["height"] - WINDOW["y"]}) == 0, "something lies where the window goes"
    program = Program()
    seen = {"hello": program.ask("hello", type="hello", protocolVersion=8)["type"]}
    bound = program.ask("bind", type="nvst-bind")
    assert bound["type"] == "nvst-bound", bound
    peer = seat.MediaPeer(bound)
    pictures, units = video.Video(seat.HOST), video.pictures(180)
    stand_in = seat.Seat(peer.fingerprint, pictures.port)
    seen["surface before a session"] = program.ask("place", type="surface", surface=surface(WINDOW))
    context = {"session": {"sessionId": "seat-session-id", "serverIp": "127.0.0.1", "iceServers": [], "rtspsEndpoints": [f"rtsps://127.0.0.1:{stand_in.port}"],
                           "mediaConnectionInfo": {"ip": seat.HOST, "port": seat.MEDIA_PORT, "usage": 17}, "connectionInfo": [{"ip": seat.HOST, "port": seat.MEDIA_PORT, "usage": 17}]},
               "settings": {"transportMode": "nvst", "codec": "H264", "resolution": "1920x1080", "fps": 60, "maxBitrateMbps": 50, "microphoneMode": "disabled"}, "shortcuts": {}}
    seen["start"] = program.ask("start", type="start", context=context)
    if seen["start"] and seen["start"]["type"] == "ok":
        program.wait(lambda: any(e["type"] == "input-ready" for e in program.events), 5)
        pictures.play(units)
        time.sleep(1)
        with open(SCREENSHOT, "wb") as file:
            file.write(screen())
        seen["the picture fills its place"] = bright(WINDOW) > 0.9
        # The stream goes on for the rest, a second at a time, each beginning with a keyframe.
        ended = threading.Event()
        def stream():
            while not ended.is_set():
                pictures.play(units[:video.FPS])
        streaming = threading.Thread(target=stream, daemon=True)
        streaming.start()
        use(program, Player(), peer, seen)
        if sys.platform == "darwin":
            seen["the window is on the main thread"] = main_thread_has_window(program.process.pid)
        seen["move"] = program.ask("move", type="surface", surface=surface(MOVED))
        time.sleep(0.5)
        seen["it moved"] = bright({**MOVED, "x": WINDOW["x"] + WINDOW["width"], "width": 160}) > 0.9 and bright({**WINDOW, "width": 160}) < 0.1
        seen["hide"] = program.ask("hide", type="surface", surface=surface(MOVED, False))
        time.sleep(0.5)
        seen["it is gone"] = bright(MOVED) < 0.1
        seen["show"] = program.ask("show", type="surface", surface=surface(WINDOW))
        time.sleep(0.5)
        seen["it is back"] = bright(WINDOW) > 0.9
        seen["pause"] = program.ask("pause", type="input-paused", paused=True)
        said = lambda status: sum(e.get("status") == status for e in program.events) >= 2
        seen["both sockets paused"] = program.wait(lambda: said("paused"), 5)
        seen["resume"] = program.ask("resume", type="input-paused", paused=False)
        seen["both sockets resumed"] = program.wait(lambda: program.events and said("streaming"), 5)
        time.sleep(1)
        seen["it plays on"] = bright(WINDOW) > 0.9
        seen["stop"] = program.ask("stop", type="stop", reason="done")
        ended.set()
        streaming.join()
        time.sleep(0.5)
        seen["gone after the session"] = bright(WINDOW) < 0.1
    seen["exit code"] = program.end()
    program.reader.join(5)
    peer.end()
    # Which pictures come too late, and what the pauses between them set off, is chance.
    chance = re.compile("Low-latency (present|video|linux-present) queues dropped|Attempting bounded NVST recovery|Dropped NVST datagram: Paused|Recovering NVST packet gap")
    seen["events"] = sorted((e for e in program.events if e["type"] != "telemetry" and not chance.search(e.get("message") or "")), key=lambda e: json.dumps(e, sort_keys=True))
    print(seat.mask(json.dumps(seen, indent=1, sort_keys=True), bound, stand_in))


main()
