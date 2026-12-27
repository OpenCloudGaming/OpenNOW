"""Runs many sessions and far more frames than Blood has handles for in one process, and watches what they leave behind.

Usage: soak.py FAULTY_LIBRARY PEER_PROGRAM CERTIFICATE KEY soak. soak.sh prepares all of that.

Blood has one table of handles for the whole process, with 65,535 places. The library is the one with faults added, which
gives a made-up frame whenever it is asked for one, so the frames that can be held at once are the places that are free.
"""
import ctypes
import os
import re
import shutil
import subprocess
import sys
import time
import traceback

import seat
import video

# The first sessions load libraries and fill caches and heaps.
WARM_UP, SESSIONS = 20, 20
FRAMES = 100_000
RENDER_FAILED = 10
# What a process with one streamer and no session may take.
PLACES, MOST_PLACES = 65_535, 10
# How much SESSIONS or FRAMES may add to the rest. A heap can grow once and stay so. A leak grows each time, so both of
# two rounds must be over this.
MOST = {"open handles": 10, "threads": 2, "memory in MB": 10}
# Direct3D or Metal. Nothing is drawn, so nobody looks at the device. On Linux a session in Qt needs a GPU that decodes, so
# there the sessions decode in software, as they do without Qt.
GRAPHICS = {"win32": 1, "darwin": 3}.get(sys.platform)


class GraphicsContext(ctypes.Structure):
    _fields_ = [("version", ctypes.c_uint32), ("struct_size", ctypes.c_size_t), ("api", ctypes.c_uint32), ("instance", ctypes.c_void_p),
                ("physical_device", ctypes.c_void_p), ("device", ctypes.c_void_p), ("queue", ctypes.c_void_p), ("family", ctypes.c_uint32), ("abilities", ctypes.c_uint32)]


def used():
    """The process's handles, threads and memory in MB. None is a number that this system does not give."""
    if sys.platform == "win32":
        class Memory(ctypes.Structure):
            _fields_ = [("size", ctypes.c_uint32), ("faults", ctypes.c_uint32)] + [(f"_{i}", ctypes.c_size_t) for i in range(8)] + [("private", ctypes.c_size_t)]
        kernel32 = ctypes.WinDLL("kernel32")
        kernel32.GetCurrentProcess.restype = ctypes.c_void_p
        process, handles, memory = ctypes.c_void_p(kernel32.GetCurrentProcess()), ctypes.c_uint32(), Memory(ctypes.sizeof(Memory))
        assert kernel32.GetProcessHandleCount(process, ctypes.byref(handles)) and kernel32.K32GetProcessMemoryInfo(process, ctypes.byref(memory), memory.size)
        # A thread is a handle here, so the handles count the threads as well.
        return handles.value, None, memory.private / 2**20
    if sys.platform == "darwin":
        listed = subprocess.run(["ps", "-M", "-o", "rss=", "-p", str(os.getpid())], stdout=subprocess.PIPE, text=True, check=True).stdout.splitlines()
        # The resident size also counts pages that were freed and that macOS has not taken back yet, so it grows without a leak.
        class Usage(ctypes.Structure):
            _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [(f"_{i}", ctypes.c_uint64) for i in range(7)] + [("footprint", ctypes.c_uint64)] + [(f"_{i}", ctypes.c_uint64) for i in range(7, 9)]
        usage = Usage()
        assert ctypes.CDLL(None).proc_pid_rusage(os.getpid(), 0, ctypes.byref(usage)) == 0
        return len(os.listdir("/dev/fd")), len([line for line in listed if line.strip()]), usage.footprint / 2**20
    status = open("/proc/self/status").read()
    return len(os.listdir("/proc/self/fd")), int(re.search(r"Threads:\s+(\d+)", status)[1]), int(re.search(r"VmRSS:\s+(\d+)", status)[1]) / 2**10


class Soak:
    def __init__(self):
        self.shell = seat.Shell()
        self.lib, self.handle = self.shell.lib, self.shell.handle
        self.lib.opennow_streamer_acquire_latest_frame.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p]
        self.lib.opennow_streamer_release_frame.argtypes = [ctypes.c_void_p]
        self.lib.opennow_streamer_set_graphics_context.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
        self.lib.opennow_streamer_scene_graph_shutdown.argtypes = [ctypes.c_void_p]
        self.info = ctypes.create_string_buffer(256)
        self.failed = False
        self.units = video.pictures(video.FPS // 2) if shutil.which("ffmpeg") else []
        self.pictures = video.Video(seat.HOST) if self.units else None
        self.place = seat.Seat("", self.pictures.port if self.units else seat.MEDIA_PORT)

    def acquire(self):
        frame = ctypes.c_void_p()
        status = self.lib.opennow_streamer_acquire_latest_frame(self.handle, ctypes.byref(frame), self.info)
        return status, frame.value

    def places(self):
        """How many frames can be held at once."""
        held = []
        while True:
            status, frame = self.acquire()
            if status != 0:
                break
            held.append(frame)
        assert status == RENDER_FAILED, status
        for frame in held:
            assert self.lib.opennow_streamer_release_frame(frame) == 0
        return len(held)

    def expect(self, good, what):
        self.failed |= not good
        print("ok    " if good else "FAILED", what)

    def compare(self, what, *seen):
        for at, (name, most) in enumerate(MOST.items()):
            values = [usage[at] for usage in seen]
            if None in values:
                continue
            self.expect(min(new - old for old, new in zip(values, values[1:])) <= most, f"{what}: {name} {', then '.join(f'{v:.0f}' for v in values)}")

    def count_places(self, what):
        taken = PLACES - self.places()
        self.expect(taken <= MOST_PLACES, f"{what}: {taken} handles are taken")

    def sessions(self):
        print(f"{WARM_UP + 2 * SESSIONS} sessions with {len(self.units)} pictures each")
        seen, number = [], 0
        for count in (WARM_UP, SESSIONS, SESSIONS):
            for _ in range(count):
                self.session(number)
                number += 1
            seen.append(used())
        self.compare("sessions", *seen)
        self.count_places("sessions")

    def frames(self):
        print(f"{2 * FRAMES} frames")
        seen = [used()]
        for _ in range(2):
            for number in range(FRAMES):
                status, frame = self.acquire()
                if status != 0 or self.lib.opennow_streamer_release_frame(frame) != 0:
                    self.expect(False, f"frame {number} was refused with status {status}")
                    return
            seen.append(used())
        self.compare("frames", *seen)
        self.count_places("frames")

    def session(self, number):
        shell, ask, place = self.shell, self.shell.ask, self.place
        shell.events.clear()
        bound = ask(f"bind-{number}", type="nvst-bind")
        assert bound and bound["type"] == "nvst-bound", bound
        peer = seat.MediaPeer(bound)
        place.fingerprint = peer.fingerprint
        if self.units:
            self.pictures.begin()
        media = {"ip": seat.HOST, "port": seat.MEDIA_PORT, "usage": 17}
        context = {"session": {"sessionId": "seat-session-id", "serverIp": "127.0.0.1", "iceServers": [], "rtspsEndpoints": [f"rtsps://127.0.0.1:{place.port}"],
                               "mediaConnectionInfo": media, "connectionInfo": [media], "networkTest": {"measuredDatagramBytes": 1300}},
                   "settings": {"transportMode": "nvst", "codec": "H264", "resolution": "1920x1080", "fps": video.FPS, "maxBitrateMbps": 50,
                                "nativeVideoBackend": "auto" if GRAPHICS else "software", "microphoneMode": "disabled", "replayBufferEnabled": True},
                   "shortcuts": {}}
        if GRAPHICS:
            graphics = GraphicsContext(3, ctypes.sizeof(GraphicsContext), GRAPHICS, 1, 1, 1, 1, 0, 0)
            assert self.lib.opennow_streamer_set_graphics_context(self.handle, ctypes.byref(graphics)) == 0
        try:
            started = ask(f"start-{number}", type="start", context=context)
            assert started and started["type"] == "ok", (started, place.requests)
            assert shell.wait(lambda: any(e["type"] == "input-ready" for e in shell.events), 10), shell.events
            if self.units:
                self.pictures.play(self.units)
        finally:
            stopped = ask(f"stop-{number}", type="stop", reason="done")
            peer.end()
        assert stopped and stopped["type"] == "ok", stopped
        if GRAPHICS:
            assert self.lib.opennow_streamer_scene_graph_shutdown(self.handle) == 0


def main():
    begun = time.monotonic()
    soak = Soak()
    # First, because the frames held to count the places leave gaps in the memory that sessions then fill.
    soak.sessions()
    soak.frames()
    soak.shell.destroy()
    print(f"RESULT {'failed' if soak.failed else 'passed'} in {time.monotonic() - begun:.0f} seconds")
    return soak.failed


if __name__ == "__main__":
    try:
        code = int(main())
    except BaseException:
        traceback.print_exc()
        code = 1
    sys.stdout.flush()
    sys.stderr.flush()
    # The seats' threads still wait for connections.
    os._exit(code)
