"""The Mac's screen, mouse and keys, for window_session.py. Posting events needs the Accessibility permission, which hosted runners have."""
import ctypes
import os
import re
import subprocess
import tempfile
import time


class Point(ctypes.Structure):
    _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double)]


class Rect(ctypes.Structure):
    _fields_ = [("at", Point), ("size", Point)]


QUARTZ = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
for name, result, *arguments in (
    ("CGMainDisplayID", ctypes.c_uint32),
    ("CGDisplayBounds", Rect, ctypes.c_uint32),
    ("CGEventSourceCreate", ctypes.c_void_p, ctypes.c_int32),
    ("CGEventCreate", ctypes.c_void_p, ctypes.c_void_p),
    ("CGEventGetLocation", Point, ctypes.c_void_p),
    ("CGEventCreateMouseEvent", ctypes.c_void_p, ctypes.c_void_p, ctypes.c_uint32, Point, ctypes.c_uint32),
    ("CGEventCreateScrollWheelEvent2", ctypes.c_void_p, ctypes.c_void_p, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_int32, ctypes.c_int32, ctypes.c_int32),
    ("CGEventCreateKeyboardEvent", ctypes.c_void_p, ctypes.c_void_p, ctypes.c_uint16, ctypes.c_bool),
    ("CGEventSetIntegerValueField", None, ctypes.c_void_p, ctypes.c_uint32, ctypes.c_int64),
    ("CGEventSetFlags", None, ctypes.c_void_p, ctypes.c_uint64),
    ("CGEventPost", None, ctypes.c_uint32, ctypes.c_void_p),
    ("CGPreflightPostEventAccess", ctypes.c_bool),
    ("CFRelease", None, ctypes.c_void_p),
):
    function = getattr(QUARTZ, name)
    function.restype, function.argtypes = result, arguments

MOVED, WHEEL_LINES = 5, 1
CLICK_COUNT, DELTA_X, DELTA_Y = 1, 4, 5
# X's button number: the Mac's events for down and up, and its number.
BUTTONS = {1: (1, 2, 0), 3: (3, 4, 1)}
# X's name for a key: the Mac's code, and the flag it sets while it is down.
KEYS = {0x61: (0, 0), 0x67: (5, 0), 0xFF1B: (53, 0), 0xFFC2: (96, 0), 0xFFE1: (56, 0x20002), 0xFFE3: (59, 0x40001)}


class Player:
    """Moves the Mac's mouse and presses its keys, by X's names for them."""

    def __init__(self):
        assert QUARTZ.CGPreflightPostEventAccess(), "macOS lets this program press no keys"
        self.source = QUARTZ.CGEventSourceCreate(1)
        self.held = 0

    def post(self, event):
        QUARTZ.CGEventPost(0, event)
        QUARTZ.CFRelease(event)
        time.sleep(0.08)

    def mouse(self, kind, at, button=0, **fields):
        event = QUARTZ.CGEventCreateMouseEvent(self.source, kind, at, button)
        for field, value in fields.items():
            QUARTZ.CGEventSetIntegerValueField(event, globals()[field], value)
        self.post(event)

    def where(self):
        event = QUARTZ.CGEventCreate(None)
        at = QUARTZ.CGEventGetLocation(event)
        QUARTZ.CFRelease(event)
        return at

    def move(self, x, y):
        self.mouse(MOVED, Point(x, y))

    def push(self, x, y):
        at = self.where()
        self.mouse(MOVED, Point(at.x + x, at.y + y), DELTA_X=x, DELTA_Y=y)

    def click(self, button):
        if button == 4:
            self.post(QUARTZ.CGEventCreateScrollWheelEvent2(self.source, WHEEL_LINES, 1, 1, 0, 0))
            return
        *kinds, number = BUTTONS[button]
        for kind in kinds:
            self.mouse(kind, self.where(), number, CLICK_COUNT=1)

    def press(self, *symbols):
        keys = [KEYS[symbol] for symbol in symbols]
        for (code, flag), pressed in [(key, True) for key in keys] + [(key, False) for key in reversed(keys)]:
            self.held = self.held | flag if pressed else self.held & ~flag
            event = QUARTZ.CGEventCreateKeyboardEvent(self.source, code, pressed)
            QUARTZ.CGEventSetFlags(event, self.held)
            self.post(event)


def size():
    """In points, which is how windows are placed."""
    bounds = QUARTZ.CGDisplayBounds(QUARTZ.CGMainDisplayID())
    return f"{bounds.size.x:.0f}x{bounds.size.y:.0f}"


def screen():
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, "screen.png")
        subprocess.run(["screencapture", "-x", path], check=True)
        return subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-vf", "scale=" + os.environ["SCREEN_SIZE"].replace("x", ":"), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
                              stdout=subprocess.PIPE, check=True).stdout


def main_thread_has_window(process):
    """Whether the main thread of `process` takes AppKit's events, which is what a window's thread does."""
    said = subprocess.run(["sudo", "-n", "sample", str(process), "2", "-mayDie"], stdout=subprocess.PIPE, text=True, check=True).stdout
    # It is the first thread. Its first line varies with how busy it was.
    main = re.split(r"(?m)^ +\d+ (?=Thread_)", said)[1]
    assert re.match(r"Thread_\d+(: Main Thread| .*com\.apple\.main-thread)", main), main[:200]
    return "nextEventMatching" in main


if __name__ == "__main__":
    print(size())
