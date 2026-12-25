"""A stand-in seat without NVST: signaling over WebSocket, and a WebRTC peer that sends the video.

Usage: webrtc_seat.py LIBRARY PEER_PROGRAM CERTIFICATE KEY SCENARIO, where PEER_PROGRAM is built from webrtc_peer. Prints
what the seat, its media peer and the shell saw, like seat.py.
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

import video
from seat import PEER, SCENARIO, Seat, Shell, compare

WHAT = SCENARIO.removeprefix("webrtc").removeprefix("-")
PICTURES = 180
# str0m takes no link-local address, which is all that some machines have.
HOST = "127.0.0.1"


class Peer:
    """str0m, which offers the session."""

    def __init__(self):
        self.lines = []
        self.changed = threading.Condition()
        self.process = subprocess.Popen([PEER, HOST, "h264"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        threading.Thread(target=self.read, daemon=True).start()
        assert self.wait(lambda: self.lines, 5)
        _, self.port, offer = self.lines.pop(0).split(" ", 2)
        self.offer = json.loads(offer)

    def read(self):
        for line in self.process.stdout:
            with self.changed:
                self.lines.append(line.strip())
                self.changed.notify_all()

    def wait(self, found, seconds):
        with self.changed:
            return bool(self.changed.wait_for(found, seconds))

    def tell(self, command):
        try:
            self.process.stdin.write(command + "\n")
            self.process.stdin.flush()
        except BrokenPipeError:
            pass

    def inputs(self):
        """What came on the input channel, but for the heartbeats, with the times left out."""
        out = []
        for line in list(self.lines):
            data = bytes.fromhex(line.split()[1]) if line.startswith("DATA ") else b""
            if len(data) < 22 or data[0] != 0x23:
                if data and data.hex() != "02000000":
                    out.append(data.hex())
                continue
            timed = "time" if any(data[-8:]) else "none"
            out.append(f"{data[9:-8].hex()} {timed}")
        return out

    def end(self):
        self.process.kill()
        self.process.wait()


class SignalingSeat(Seat):
    def __init__(self, peer):
        self.peer = peer
        self.stream = None
        self.lock = threading.Lock()
        super().__init__("", 0)

    def send(self, message):
        with self.lock:
            self.reply(self.stream, 1, (message if isinstance(message, str) else json.dumps(message)).encode())

    def tell(self, payload, number):
        self.send({"peer_msg": {"from": 9, "to": 7, "msg": payload if isinstance(payload, str) else json.dumps(payload)}, "ackid": number})

    def attend(self, stream):
        if not self.upgrade(stream):
            return
        self.stream = stream
        _, payload = self.frame(stream)
        self.requests.append(payload.decode())
        self.send({"peer_info": {"name": json.loads(payload)["peer_info"]["name"], "id": 7}, "ackid": 1})
        self.send({"hb": 1})
        candidate = {"candidate": f"candidate:1 1 udp 2130706431 {HOST} {self.peer.port} typ host", "sdpMid": "0", "sdpMLineIndex": 0}
        if WHAT == "early-candidate":
            self.tell(candidate, 5)
        if WHAT == "many-candidates":
            for number in range(65):
                self.tell(candidate, 10 + number)
        if WHAT == "bad-json":
            self.send("{")
        if WHAT == "removed":
            self.send({"error": "peerRemoved"})
        if WHAT == "denied":
            self.send({"error": "denied"})
        if WHAT not in ("no-offer", "stop-early", "destroy-early"):
            self.tell({"type": "offer", "sdp": "v=0\r\n" if WHAT == "bad-offer" else self.peer.offer}, 2)
        while True:
            opcode, payload = self.frame(stream)
            if opcode == 8:
                self.requests.append("close " + payload.hex())
                return
            if opcode != 1:
                continue
            text = payload.decode()
            if text == '{"hb":1}':
                continue
            self.requests.append(text)
            message = json.loads(json.loads(text).get("peer_msg", {}).get("msg", "{}"))
            if message.get("type") == "answer" and WHAT != "deaf":
                self.peer.tell("ANSWER " + json.dumps(message["sdp"]))


def says(shell, **wanted):
    return any(all(e.get(k) == v for k, v in wanted.items()) for e in shell.events)


def play(shell, seat, peer, seen, folder, units, number):
    seen["connected"] = peer.wait(lambda: "CONNECTED" in peer.lines, 10)
    seen["takes input"] = shell.wait(lambda: says(shell, type="input-ready"), 5)
    if not seen["takes input"]:
        return
    seen["pulse"] = shell.ask("pulse", type="anti-afk-pulse")
    seen["pulse arrived"] = peer.wait(lambda: len(peer.inputs()) >= 2, 5)
    raw = ctypes.c_bool()
    seen["capture"] = shell.lib.opennow_streamer_set_capture_active(shell.handle, True, True, None, ctypes.byref(raw))
    press = lambda key, pressed: shell.lib.opennow_streamer_submit_key(shell.handle, key, 0, pressed)
    seen["keys"] = [press(0x41, True), press(0x41, False), press(0x42, True)]
    seen["arrived before"] = peer.wait(lambda: len(peer.inputs()) >= 5, 5)
    seen["pause"] = shell.ask("pause", type="input-paused", paused=True)
    seen["let go"] = peer.wait(lambda: len(peer.inputs()) >= 6, 5)
    seen["pulse while paused"] = shell.ask("pulse-2", type="anti-afk-pulse")
    seen["resume"] = shell.ask("resume", type="input-paused", paused=False)
    seen["pulse again"] = shell.ask("pulse-3", type="anti-afk-pulse")
    seen["arrived after"] = peer.wait(lambda: len(peer.inputs()) >= 8, 5)
    seen["microphone"] = shell.ask("mic", type="microphone-toggle")
    seen["key held to the end"] = press(0x43, True)
    seen["arrived last"] = peer.wait(lambda: len(peer.inputs()) >= 9, 5)
    if WHAT in ("bye", "reoffer", "cut", "channel-closed", "gone"):
        disturb(shell, seat, peer, seen)
        return
    peer.tell("PLAY " + os.path.join(folder, "pictures"))
    # The first picture of a WebRTC session counts as a gap, which would end a recording. This one begins with the second keyframe.
    time.sleep(0.3)
    path = os.path.join(folder, f"take{number}.mkv")
    seen["recording"] = shell.ask("record", type="recording-start", outputPath=path)
    assert peer.wait(lambda: "PLAYED" in peer.lines, 20)
    time.sleep(1)
    if WHAT == "destroy":
        seen["destroyed quickly"] = shell.destroy() < 3
    else:
        seen["recorded"] = shell.ask("recorded", type="recording-stop")
    taken, same = compare(path, units)
    seen["pictures recorded as sent"] = f"{same} of {taken}"
    seen["telemetry says"] = sorted([e for e in shell.events if e["type"] == "telemetry"][-1])


def disturb(shell, seat, peer, seen):
    if WHAT == "bye":
        seat.tell("BYE", 30)
    if WHAT == "reoffer":
        seat.tell({"type": "offer", "sdp": peer.offer}, 30)
    if WHAT == "cut":
        seat.stream.shutdown(2)
    if WHAT == "channel-closed":
        peer.tell("CLOSE")
    if WHAT == "gone":
        peer.end()
    seen["ended by itself"] = shell.wait(lambda: says(shell, type="status", status="stopped"), 60)
    seen["pulse after"] = shell.ask("late", type="anti-afk-pulse")


def tidy(value, names):
    """Hides ports, credentials and what each side makes up, also inside messages carried as text."""
    if isinstance(value, dict):
        return {k: tidy(v, names) for k, v in value.items()}
    if isinstance(value, list):
        return [tidy(v, names) for v in value]
    if not isinstance(value, str):
        return value
    if value.startswith("{"):
        try:
            return tidy(json.loads(value), names)
        except ValueError:
            pass
    if "\n" in value:
        return [tidy(line, names) for line in value.splitlines()]
    for made_up, name in names:
        value = re.sub(rf"(?<!\w){re.escape(str(made_up))}(?!\w)", name, value)
    for pattern, name in ((r"[0-9A-F]{2}(:[0-9A-F]{2}){31}", "FINGERPRINT"), (r"peer-[0-9a-f]{24}", "OUR-NAME"), (r"(ice-ufrag|iceUserNameFragment|ice-pwd|icePassword):\S+", r"\1:OURS"),
                          (r"ufrag \S+", "ufrag OURS"), (r"candidate:\S+ (\d) udp (\d+) HOST \d+", r"candidate:OURS \1 udp \2 HOST OUR-PORT"), (r"^o=str0m-?\S* \d+", "o=OURS"),
                          (r"^o=- \d+", "o=OURS"), (r"WMS( \S+)*$", lambda found: "WMS" + " STREAM" * found[0].count(" ")), (r"^a=msid:.*", "a=msid:OURS"), (r"^a=ssrc(-group:\w+|):?.*", "a=ssrc"),
                          (r"invalid peer certificate: UnknownIssuer|unable to get local issuer certificate", "TLS-UNTRUSTED"), (r"^/.*/take\S*\.mkv$", "TAKE"),
                          # An address in Rust, an offset in Blood.
                          (r"PointerOffset\(\w+\)", "PointerOffset")):
        value = re.sub(pattern, name, value)
    return value


def session(shell, seen, folder, units, number=""):
    peer = Peer()
    seat = SignalingSeat(peer)
    codec = "AV1" if WHAT == "av1" else "H264"
    media = "localhost" if WHAT == "named" else HOST
    context = {"session": {"sessionId": "seat-session-id", "serverIp": "127.0.0.1", "signalingUrl": f"{'ws' if WHAT == 'plain' else 'wss'}://127.0.0.1:{seat.port}/nvst/",
                           "signalingReconnect": WHAT == "reconnect", "iceServers": [], "mediaConnectionInfo": {"ip": media, "port": int(peer.port), "usage": 15}},
               "settings": {"transportMode": "webrtc", "codec": codec, "resolution": "1920x1080", "fps": 60, "maxBitrateMbps": 50, "nativeVideoBackend": "software", "replayBufferEnabled": True},
               "shortcuts": {}}
    begun = time.monotonic()
    started = seen["start"] = shell.ask("start" + number, type="start", context=context)
    ended = lambda: says(shell, type="status", status="stopped")
    if started["type"] == "ok":
        if WHAT in ("stop-early", "destroy-early"):
            deadline = time.monotonic() + 5
            while not seat.requests[1:] and time.monotonic() < deadline:
                time.sleep(0.005)
        elif WHAT in ("", "destroy", "bye", "reoffer", "cut", "channel-closed", "gone", "twice", "reconnect", "early-candidate", "named"):
            play(shell, seat, peer, seen, folder, units, number)
        else:
            seen["ended by itself"] = shell.wait(ended, 60)
            seen["waited"] = round((time.monotonic() - begun) / 5) * 5
    if "destroy" not in WHAT:
        seen["stop"] = shell.ask("stop" + number, type="stop", reason="done")
    elif WHAT == "destroy-early":
        seen["destroyed quickly"] = shell.destroy() < 3
    time.sleep(0.3)
    peer.end()
    seen["opened"] = sorted(line for line in peer.lines if line.startswith("OPEN"))
    seen["inputs"] = peer.inputs()
    seen["connections"] = seat.connections
    # A failed session may close its connection on the last acknowledgements.
    seen["requests"] = [r for r in seat.requests if WHAT != "many-candidates" or not r.startswith('{"ack":')]
    # Several threads report, so only the order within each kind is certain.
    seen["events"] = sorted((e for e in shell.events if e["type"] != "telemetry"), key=lambda e: e["type"])
    shell.events.clear()
    names = [(peer.port, "PEER-PORT"), (seat.port, "SEAT-PORT"), (HOST, "HOST")]
    return tidy(seen, names + [(mid, f"MID-{at}") for at, mid in enumerate(re.findall(r"a=mid:(\S+)", peer.offer))])


def main():
    shell = Shell()
    with tempfile.TemporaryDirectory() as folder:
        units = video.pictures(PICTURES)
        with open(os.path.join(folder, "pictures"), "wb") as out:
            for unit in units:
                out.write(struct.pack(">I", len(unit)) + unit)
        seen = [session(shell, {}, folder, units)]
        if WHAT == "twice":
            seen.append(session(shell, {}, folder, units, "-2"))
    if "destroy" not in WHAT:
        seen.append({"destroyed quickly": shell.destroy() < 3})
    print(json.dumps(seen, indent=1, sort_keys=True))


if __name__ == "__main__":
    main()
