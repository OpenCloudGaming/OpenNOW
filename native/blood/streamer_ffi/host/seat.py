"""A stand-in GeForce NOW seat, and a shell that starts a session on it through the C library.

Usage: seat.py LIBRARY PEER_PROGRAM CERTIFICATE KEY SCENARIO. Prints what the seat, its media peer and the shell saw,
with ports, credentials, times and the TLS library's own words masked. seat.sh runs every scenario on a Rust and a Blood library.
"""
import base64
import ctypes
import hashlib
import json
import os
import re
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import threading
import time

import video

LIBRARY, PEER, CERTIFICATE, KEY, SCENARIO = sys.argv[1:6]
ABI = 18


def free_port(kind):
    with socket.socket(socket.AF_INET, kind) as s:
        s.bind(("0.0.0.0", 0))
        return s.getsockname()[1]


def local_address():
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.connect(("1.1.1.1", 9))
        return s.getsockname()[0]


HOST = local_address()
MEDIA_PORT = free_port(socket.SOCK_DGRAM)


class Shell:
    """What Qt does: it owns the streamer and hears its answers and events."""

    Message = ctypes.CFUNCTYPE(None, ctypes.POINTER(ctypes.c_uint8), ctypes.c_size_t, ctypes.c_void_p)

    class Config(ctypes.Structure):
        _fields_ = [("abi_version", ctypes.c_uint32), ("struct_size", ctypes.c_size_t), ("commands", ctypes.c_size_t), ("responses", ctypes.c_size_t),
                    ("events", ctypes.c_size_t), ("max_command", ctypes.c_size_t), ("on_response", ctypes.c_void_p), ("on_event", ctypes.c_void_p),
                    ("on_frame", ctypes.c_void_p), ("on_cursor", ctypes.c_void_p), ("user", ctypes.c_void_p), ("vulkan", ctypes.c_void_p), ("adapter", ctypes.c_uint64)]

    def __init__(self):
        self.lib = ctypes.CDLL(LIBRARY)
        self.lib.opennow_streamer_send.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t]
        self.lib.opennow_streamer_submit_key.argtypes = [ctypes.c_void_p, ctypes.c_uint16, ctypes.c_uint16, ctypes.c_bool]
        self.lib.opennow_streamer_set_capture_active.argtypes = [ctypes.c_void_p, ctypes.c_bool, ctypes.c_bool, ctypes.c_void_p, ctypes.POINTER(ctypes.c_bool)]
        self.lib.opennow_streamer_destroy.argtypes = [ctypes.c_void_p]
        if "SEAT_LOG" in os.environ:
            self.lib.opennow_streamer_set_log_file(os.environ["SEAT_LOG"].encode())
        self.changed = threading.Condition()
        self.answers, self.events = [], []
        self.keep = [self.Message(self.hear(self.answers)), self.Message(self.hear(self.events))]
        on_response, on_event = (ctypes.cast(f, ctypes.c_void_p).value for f in self.keep)
        config = self.Config(ABI, ctypes.sizeof(self.Config), 64, 64, 1024, 0, on_response, on_event, None, None, None, None, 0)
        self.handle = ctypes.c_void_p()
        assert self.lib.opennow_streamer_create(ctypes.byref(config), ctypes.byref(self.handle)) == 0

    def hear(self, into):
        def on(data, length, _user):
            value = json.loads(ctypes.string_at(data, length))
            with self.changed:
                into.append(value)
                self.changed.notify_all()
        return on

    def send(self, command):
        data = json.dumps(command).encode()
        assert self.lib.opennow_streamer_send(self.handle, data, len(data)) == 0

    def wait(self, found, seconds):
        with self.changed:
            return self.changed.wait_for(found, seconds)

    def answer(self, id, seconds=40):
        self.wait(lambda: any(a.get("id") == id for a in self.answers), seconds)
        return next((a for a in self.answers if a.get("id") == id), None)

    def ask(self, id, **command):
        """An answer to an earlier command with the same id does not count."""
        with self.changed:
            self.answers[:] = [a for a in self.answers if a.get("id") != id]
        self.send({"id": id, **command})
        return self.answer(id)

    def destroy(self):
        begun = time.monotonic()
        assert self.lib.opennow_streamer_destroy(self.handle) == 0
        return time.monotonic() - begun


class MediaPeer:
    """str0m, answering as the seat's control and audio connection."""

    def __init__(self, bound):
        self.lines = []
        self.changed = threading.Condition()
        arguments = {"bind-ip": HOST, "remote-ip": HOST, "port": MEDIA_PORT, "remote-port": bound["port"], "local-ufrag": "peer-ufrag-01",
                     "local-password": "peer-password-value-0000000001", "remote-ufrag": bound["iceUsernameFragment"], "remote-password": bound["icePassword"], "timeout-ms": 90000}
        self.process = subprocess.Popen([PEER] + [part for k, v in arguments.items() for part in ("--" + k, str(v))], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        threading.Thread(target=self.read, daemon=True).start()
        assert self.wait(lambda: self.lines, 5)
        self.fingerprint = self.lines[0].split()[1]

    def read(self):
        for line in self.process.stdout:
            with self.changed:
                self.lines.append(line.strip())
                self.changed.notify_all()

    def wait(self, found, seconds):
        with self.changed:
            return self.changed.wait_for(found, seconds)

    def tell(self, command):
        self.process.stdin.write(command + "\n")
        self.process.stdin.flush()

    def end(self):
        self.process.kill()
        self.process.wait()


class Seat:
    """The RTSPS end: RTSP in WebSocket messages over TLS."""

    def __init__(self, fingerprint, video_port):
        self.fingerprint = fingerprint
        self.video_port = video_port
        self.requests = []
        self.connections = 0
        self.context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.context.load_cert_chain(CERTIFICATE, KEY)
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.port = self.listener.getsockname()[1]
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            raw, _ = self.listener.accept()
            self.connections += 1
            try:
                with self.context.wrap_socket(raw, server_side=True) as stream:
                    self.attend(stream)
            except (OSError, ssl.SSLError, EOFError) as error:
                self.requests.append("connection ended: " + type(error).__name__)

    def attend(self, stream):
        if not self.upgrade(stream):
            return
        while True:
            opcode, payload = self.frame(stream)
            if opcode == 8:
                self.requests.append("close " + payload.hex())
                self.reply(stream, 8, payload)
                return
            if opcode == 9:
                self.reply(stream, 10, payload)
            if opcode in (1, 2):
                text = payload.decode()
                self.requests.append(text)
                answer = self.answer(text)
                if answer is None:
                    return
                self.reply(stream, 1, answer.encode())

    def upgrade(self, stream):
        """Whether the connection now speaks WebSocket."""
        head = b""
        while b"\r\n\r\n" not in head:
            chunk = stream.recv(4096)
            if not chunk:
                raise EOFError
            head += chunk
        lines = head.decode().split("\r\n")
        headers = {k.lower(): v.strip() for k, v in (line.split(":", 1) for line in lines[1:] if ":" in line)}
        self.requests.append(lines[0] + " " + json.dumps({k: v for k, v in sorted(headers.items()) if k.startswith(("x-nv", "content", "sec-websocket-version"))}))
        for name, status in (("http-503", "503 Service Unavailable"), ("http-403", "403 Forbidden"), ("http-404", "404 Not Found")):
            if SCENARIO.removeprefix("webrtc-") == name:
                stream.sendall(f"HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n".encode())
                return False
        accept = base64.b64encode(hashlib.sha1((headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        protocol = f"Sec-WebSocket-Protocol: {headers['sec-websocket-protocol']}\r\n" if "sec-websocket-protocol" in headers else ""
        stream.sendall(f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n{protocol}\r\n".encode())
        return True

    def frame(self, stream):
        def exactly(count):
            data = b""
            while len(data) < count:
                chunk = stream.recv(count - len(data))
                if not chunk:
                    raise EOFError
                data += chunk
            return data
        first, second = exactly(2)
        length = second & 127
        if length == 126:
            length = struct.unpack(">H", exactly(2))[0]
        elif length == 127:
            length = struct.unpack(">Q", exactly(8))[0]
        mask = exactly(4)
        return first & 15, bytes(b ^ mask[i % 4] for i, b in enumerate(exactly(length)))

    def reply(self, stream, opcode, payload):
        length = bytes([len(payload)]) if len(payload) < 126 else bytes([126]) + struct.pack(">H", len(payload))
        stream.sendall(bytes([0x80 | opcode]) + length + payload)

    def offer(self):
        attributes = {"general.nativeRtcOnBundlePort": 1, "general.pingVersion": 6, "general.iceUserNameFragmentV2": "peer-ufrag-01",
                      "general.icePasswordV2": "peer-password-value-0000000001", "general.dtlsFingerprintV2": self.fingerprint, "general.rtcpOnSctp": 1,
                      "video[0].refPicInvalidation": 1, "ri.hidDeviceMask": 0, "general.rtcMicOnNativeBundle": 1,
                      "runtime.encryptionKey": "000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F", "runtime.encryptionKeyId": 7}
        if SCENARIO == "unified":
            attributes["general.enableUnifiedSocket"] = 1
        if SCENARIO == "no-play":
            attributes["general.disablePlay"] = 1
        if SCENARIO == "old-seat":
            attributes["general.nativeRtcOnBundlePort"] = 0
        if SCENARIO == "no-password":
            del attributes["general.icePasswordV2"]
        lines = ["v=0", "o=- 0 0 IN IP4 127.0.0.1", "s=NVIDIA Streaming Server"] + [f"a=x-nv-{k}:{v}" for k, v in attributes.items()]
        return "\r\n".join(lines + ["m=video 0 RTP/AVP", "a=control:streamid=video/0/0", ""])

    def answer(self, request):
        method = request.split(" ", 1)[0]
        sequence = re.search(r"(?im)^cseq:\s*(\d+)", request).group(1)
        headers, body, status = "", "", "200 OK"
        if SCENARIO == "drop-after-setup" and method == "ANNOUNCE":
            return None
        if SCENARIO == "refuse-" + method.lower():
            status = "454 Session Not Found"
        elif method == "DESCRIBE":
            headers, body = "Session: seat-session;timeout=60\r\n", self.offer()
        elif method == "SETUP":
            headers = f"Transport: unicast;source={HOST};X-GS-ServerPort={self.video_port}-{self.video_port}\r\nX-Nv-Ping: 6\r\nX-Nv-Ping-Payload: peer-ufrag-01\r\n"
        return f"RTSP/1.0 {status}\r\nCSeq: {sequence}\r\n{headers}Content-Length: {len(body)}\r\n\r\n{body}"


def main():
    shell = Shell()
    bound = shell.ask("bind", type="nvst-bind")
    assert bound["type"] == "nvst-bound", bound
    sessions = [bound]
    peer = MediaPeer(bound)
    if SCENARIO == "silent-media":
        peer.end()
    pictures = video.Video(HOST) if SCENARIO.startswith("video") else None
    units = video.pictures(180) if pictures else []
    seat = Seat(peer.fingerprint, pictures.port if pictures else MEDIA_PORT)
    seen = {}
    context = {"session": {"sessionId": "seat-session-id", "serverIp": "127.0.0.1", "iceServers": [], "rtspsEndpoints": [f"rtsps://127.0.0.1:{seat.port}"],
                           "mediaConnectionInfo": {"ip": HOST, "port": MEDIA_PORT, "usage": 17}, "connectionInfo": [{"ip": HOST, "port": MEDIA_PORT, "usage": 17}],
                           "networkTest": {"measuredDatagramBytes": 1300}},
               "settings": {"transportMode": "nvst", "codec": "H264", "resolution": "1920x1080", "fps": 60, "maxBitrateMbps": 50, "nativeVideoBackend": "software", "microphoneMode": "disabled",
                            "replayBufferEnabled": True},
               "shortcuts": {}}
    shell.send({"id": "start", "type": "start", "context": context})
    if SCENARIO in ("stop-while-starting", "destroy-while-starting"):
        deadline = time.monotonic() + 10
        while not any(r.startswith("ANNOUNCE") for r in list(seat.requests)) and time.monotonic() < deadline:
            time.sleep(0.005)
    if SCENARIO == "destroy-while-starting":
        seen["destroyed quickly"] = shell.destroy() < 3
        seen["start"] = shell.answer("start", 0)
    else:
        if SCENARIO == "stop-while-starting":
            seen["stop first"] = shell.ask("early", type="stop", reason="changed my mind")
        begun = time.monotonic()
        started = seen["start"] = shell.answer("start")
        if SCENARIO == "silent-media":
            seen["waited"] = round((time.monotonic() - begun) / 5) * 5
        if started and started["type"] == "ok":
            watch(shell, pictures, units, seen) if pictures else play(shell, peer, seen)
        if SCENARIO != "video-destroy":
            seen["stop"] = shell.ask("stop", type="stop", reason="done")
            seen["unbind"] = shell.ask("unbind", type="nvst-unbind")
        if SCENARIO == "twice":
            peer.end()
            sessions.append(shell.ask("bind-2", type="nvst-bind"))
            peer = MediaPeer(sessions[1])
            seat.fingerprint = peer.fingerprint
            shell.events.clear()
            seen["second"] = {"start": shell.ask("start-2", type="start", context=context)}
            play(shell, peer, seen["second"])
            seen["second"]["stop"] = shell.ask("stop-2", type="stop", reason="done again")
        if SCENARIO != "video-destroy":
            seen["destroyed quickly"] = shell.destroy() < 3
    time.sleep(0.3)
    peer.end()
    # Several threads report, so only the order within each kind is certain.
    seen["events"] = sorted((e for e in shell.events if e["type"] != "telemetry"), key=lambda e: e["type"])
    seen["peer"] = sorted(l for l in peer.lines if l.startswith(("CONNECTED", "OPEN")))
    if SCENARIO.endswith("while-starting"):
        # How far the connection got by then is chance.
        del seen["events"], seen["peer"]
    seen["connections"] = seat.connections
    seen["requests"] = seat.requests
    text = json.dumps(seen, indent=1, sort_keys=True)
    for one in sessions:
        text = mask(text, one, seat)
    print(text)


def play(shell, peer, seen):
    seen["channels opened"] = peer.wait(lambda: any("control_channel_reliable" in l for l in peer.lines), 5)
    shell.wait(lambda: any(e["type"] == "input-ready" for e in shell.events), 5)
    seen["unbind while playing"] = shell.ask("in-use", type="nvst-unbind")
    seen["second start"] = shell.ask("again", type="start", context={"session": {"sessionId": "x", "serverIp": "y"}, "settings": {}, "shortcuts": {}})
    seen["pulse"] = shell.ask("pulse", type="anti-afk-pulse")
    seen["pause"] = shell.ask("pause", type="input-paused", paused=True)
    # A thread for each socket takes the pause, up to 10 ms later.
    said = lambda status: sum(e.get("status") == status for e in shell.events) == (1 if SCENARIO == "unified" else 2)
    seen["both paused"] = shell.wait(lambda: said("paused"), 5)
    seen["resume"] = shell.ask("resume", type="input-paused", paused=False)
    raw = ctypes.c_bool()
    seen["capture"] = shell.lib.opennow_streamer_set_capture_active(shell.handle, True, True, None, ctypes.byref(raw))
    for pressed in (True, False):
        seen["key"] = shell.lib.opennow_streamer_submit_key(shell.handle, 0x41, 0, pressed)
    keys = lambda: [l.split()[2] for l in list(peer.lines) if re.match(r"DATA \S+ 060230000000002c0e00000000000012", l)]
    peer.wait(lambda: len(keys()) >= 4, 5)
    # Two copies of the time the key was pressed, which the pulse leaves at zero.
    seen["keys at the peer"] = [k if k[68:].strip("0") == "" else k[:68] + "+time" * (k[68:84] == k[84:100]) for k in keys()]
    # The decoder reports this on its own thread, so it may land anywhere among the other events.
    shell.wait(lambda: any(e.get("event") == "color-format-changed" for e in shell.events), 5)
    seen["both resumed"] = shell.wait(lambda: said("streaming"), 5)
    if SCENARIO == "no-video":
        seen["ended by itself"] = shell.wait(lambda: any(e["type"] == "status" and e.get("status") == "stopped" for e in shell.events), 90)
        seen["pulse after"] = shell.ask("late", type="anti-afk-pulse")


def watch(shell, pictures, units, seen):
    """Records what arrives, which must be the pictures that were sent."""
    shell.wait(lambda: any(e["type"] == "input-ready" for e in shell.events), 5)
    dropped = {
        "video": lambda picture, packet, count: False,
        # One packet in ten, which the repair packets make up for.
        "video-loss": lambda picture, packet, count: packet % 10 == 3,
        "video-shuffled": lambda picture, packet, count: False,
        "video-destroy": lambda picture, packet, count: False,
        # Three whole pictures, so that everything up to the next keyframe is worthless.
        "video-gap": lambda picture, packet, count: 70 <= picture < 73,
    }[SCENARIO]
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, "take.mkv")
        seen["recording"] = shell.ask("record", type="recording-start", outputPath=path)
        pictures.play(units, dropped, SCENARIO == "video-shuffled")
        time.sleep(0.5)
        if SCENARIO == "video-destroy":
            seen["destroyed quickly"] = shell.destroy() < 3
        else:
            seen["recorded"] = shell.ask("recorded", type="recording-stop")
        taken, same = compare(path, units)
        seen["pictures recorded as sent"] = f"{same} of {taken}"
    last = [e for e in shell.events if e["type"] == "telemetry"][-1]
    seen["telemetry says"] = sorted(last)
    if SCENARIO == "video-destroy":
        # The last message may be from before the last pictures.
        return
    seen["decoded"] = {k: v for k, v in last["decodeTimings"].items() if isinstance(v, int)}
    seen["frames"] = {k: v for k, v in last["frameStageTimings"].items() if isinstance(v, int)}


def compare(path, units):
    """How many pictures the recording shows, and how many of them are among those sent, each once and in order."""
    def shown(source, data=None):
        made = subprocess.run(["ffmpeg", "-v", "error", *source, "-map", "0:v", "-fps_mode", "passthrough", "-f", "framemd5", "-"], input=data, stdout=subprocess.PIPE, check=True).stdout.decode()
        return [line.rsplit(",", 1)[1].strip() for line in made.splitlines() if not line.startswith("#")]
    taken, sent = shown(["-i", path]), iter(shown(["-f", "h264", "-i", "-"], b"".join(units)))
    return len(taken), sum(1 for picture in taken if picture in sent)

def mask(text, bound, seat):
    text = re.sub(r"[0-9A-F]{2}(:[0-9A-F]{2}){31}", "FINGERPRINT", text)
    values = [(bound["iceUsernameFragment"], "OUR-UFRAG"), (bound["icePassword"], "OUR-PASSWORD"), 
              (HOST, "HOST")]
    for value, name in values:
        text = text.replace(json.dumps(value)[1:-1], name)
    for value, name in ((bound["port"], "OUR-PORT"), (bound["mjolnirPort"], "OUR-VIDEO-PORT"), (MEDIA_PORT, "PEER-PORT"), (seat.video_port, "PEER-VIDEO-PORT"), (seat.port, "SEAT-PORT")):
        text = re.sub(rf"(?<!\d){value}(?!\d)", name, text)
    text = re.sub(r'"[^"]*/take\.mkv"', '"TAKE"', text)
    # The two TLS libraries word the same failure differently.
    for words, name in ((r"peer closed connection without sending TLS close_notify: https://\S+?(?=\")|Unexpected end of file", "TLS-CUT-OFF"),
                        (r"invalid peer certificate: UnknownIssuer|unable to get local issuer certificate", "TLS-UNTRUSTED")):
        text = re.sub(words, name, text)
    return re.sub(r"idle_for: (\d+)\.\d+s", r"idle_for: \1.TIMEs", text)


if __name__ == "__main__":
    main()
