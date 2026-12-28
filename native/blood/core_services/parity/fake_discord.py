"""Plays Discord's side of its local connection and compares what the Rust and Blood services make of it."""
import ctypes
import json
import os
import re
import socket
import struct
import tempfile
import threading
import time

HANDSHAKE, FRAME, CLOSE, PING, PONG = range(5)
PIPE = r"\\.\pipe\discord-ipc-0"


def frame(opcode, value):
    body = value if isinstance(value, bytes) else json.dumps(value).encode()
    return struct.pack("<II", opcode, len(body)) + body


class Socket:
    """A connection on a Unix socket."""

    def __init__(self, listener):
        self.stream = listener.accept()[0]
        self.stream.settimeout(0.02)

    def read(self):
        """What came in, None when nothing did yet, or no bytes at the end."""
        try:
            return self.stream.recv(65536)
        except TimeoutError:
            return None
        except OSError:
            return b""

    def write(self, data):
        # macOS holds 8 KiB, and a time limit in the middle of a frame would spoil the rest.
        self.stream.settimeout(5)
        try:
            self.stream.sendall(data)
        except OSError:
            pass
        self.stream.settimeout(0.02)

    def close(self):
        self.stream.close()


class Pipe:
    """A connection on a named pipe like the one Discord makes: bytes, and 64 KiB of room."""

    def __init__(self, handle):
        self.handle = handle

    def read(self):
        available = ctypes.c_ulong()
        if not kernel32.PeekNamedPipe(self.handle, None, 0, None, ctypes.byref(available), None):
            return b""
        if not available.value:
            time.sleep(0.005)
            return None
        data, count = ctypes.create_string_buffer(available.value), ctypes.c_ulong()
        kernel32.ReadFile(self.handle, data, available.value, ctypes.byref(count), None)
        return data.raw[:count.value]

    def write(self, data):
        kernel32.WriteFile(self.handle, data, len(data), ctypes.byref(ctypes.c_ulong()), None)

    def close(self):
        kernel32.FlushFileBuffers(self.handle)
        kernel32.CloseHandle(self.handle)


if os.name == "nt":
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateNamedPipeW.restype = ctypes.c_void_p
    for name in ("ConnectNamedPipe", "PeekNamedPipe", "ReadFile", "WriteFile", "FlushFileBuffers", "CloseHandle"):
        getattr(kernel32, name).argtypes = [ctypes.c_void_p] + [ctypes.c_void_p] * {
            "ConnectNamedPipe": 1, "PeekNamedPipe": 5, "ReadFile": 4, "WriteFile": 4}.get(name, 0)


class Server:
    """Gives each connection the next plan; the last plan repeats."""

    def __init__(self, directory, plans):
        self.plans, self.seen, self.running = plans, [], True
        if os.name != "nt":
            self.listener = socket.socket(socket.AF_UNIX)
            self.listener.bind(os.path.join(directory, "discord-ipc-0"))
            self.listener.listen()
            self.listener.settimeout(0.02)
        self.ready = threading.Event()
        self.thread = threading.Thread(target=self.accept)
        self.thread.start()
        self.ready.wait()

    def connections(self):
        while self.running:
            if os.name == "nt":
                handle = kernel32.CreateNamedPipeW(PIPE, 3, 0, 255, 65536, 65536, 0, None)
                self.ready.set()
                kernel32.ConnectNamedPipe(handle, None)
                yield Pipe(handle)
            else:
                self.ready.set()
                try:
                    yield Socket(self.listener)
                except TimeoutError:
                    pass

    def accept(self):
        for number, connection in enumerate(self.connections()):
            if self.running:
                self.seen.append(f"connection {number + 1}")
                self.serve(connection, self.plans[min(number, len(self.plans) - 1)])
            connection.close()

    def serve(self, connection, plan):
        buffered = b""
        while self.running:
            data = connection.read()
            if data == b"":
                self.seen.append("gone")
                return
            buffered += data or b""
            while len(buffered) >= 8:
                opcode, length = struct.unpack("<II", buffered[:8])
                if len(buffered) < 8 + length:
                    break
                value, buffered = json.loads(buffered[8:8 + length]), buffered[8 + length:]
                nonce = value.get("nonce")
                self.seen.append(f"{opcode} {shown(value)}")
                for answer in plan.get({HANDSHAKE: "handshake", FRAME: "activity"}.get(opcode), []):
                    if answer == "close":
                        return
                    if isinstance(answer, float):
                        time.sleep(answer)
                    else:
                        connection.write(answer.replace(b"@" * 24, (nonce or "").encode()))

    def stop(self):
        self.running = False
        while os.name == "nt" and self.thread.is_alive():
            # The thread may only now be starting to wait for a client.
            try:
                open(PIPE, "r+b", buffering=0).close()
            except OSError:
                pass
            self.thread.join(0.05)
        self.thread.join()
        if os.name != "nt":
            self.listener.close()


def shown(value):
    """A frame without what differs between any two runs."""
    text = json.dumps(value, sort_keys=True)
    assert "nonce" not in value or re.fullmatch("[0-9a-f]{24}", value["nonce"]), text
    return re.sub(r'"pid": [1-9]\d*', '"pid": 1', re.sub(r'"nonce": "[0-9a-f]{24}"', '"nonce": "x"', text))


READY = frame(FRAME, {"cmd": "DISPATCH", "evt": "READY", "data": {"v": 1}})
EVENT = frame(FRAME, {"cmd": "DISPATCH", "evt": "CURRENT_USER_UPDATE", "data": {"id": "1"}})
DONE = frame(FRAME, {"cmd": "SET_ACTIVITY", "evt": None, "nonce": "@" * 24})


def refusal(data, nonce="@" * 24):
    return frame(FRAME, {"cmd": "SET_ACTIVITY", "evt": "ERROR", "data": data, **({"nonce": nonce} if nonce else {})})


GOOD = {"handshake": [READY], "activity": [DONE]}
PLAY = {"enabled": True, "gameName": "Example Game", "kind": "streaming", "startTimestampMs": 1528245984000}
QUEUE = {"enabled": True, "gameName": "Example Game", "kind": "queued", "queuePosition": 3}
OFF = {"enabled": False}
PAUSE = {"pause": 700}

SCENARIOS = {
    "steady": ([GOOD], [PLAY, PLAY, QUEUE, PAUSE, QUEUE, OFF, OFF, PLAY]),
    "nothing listens": (None, [OFF, PLAY, PLAY, OFF]),
    "invalid parameters": ([GOOD], [{"enabled": True}, {"enabled": "true"}, {"enabled": True, "gameName": "x", "kind": "y"}]),
    "pieces and other events": ([{"handshake": [EVENT, READY[:3], 0.05, READY[3:]], "activity": [refusal({"code": 1}, "f" * 24), EVENT + DONE[:11], 0.05, DONE[11:]]}],
                                [PLAY, OFF]),
    "a flood of events": ([{"handshake": [READY], "activity": [EVENT * 500, DONE, EVENT * 500]}], [PLAY, QUEUE, PLAY, OFF]),
    "pings": ([{"handshake": [frame(PING, {"a": [1]}), READY, frame(PONG, {})], "activity": [frame(PING, {"b": 2}), DONE, frame(PING, {"c": 3})]}],
              [PLAY, PAUSE, OFF]),
    "handshake refused": ([{"handshake": [frame(FRAME, {"evt": "ERROR", "data": {"code": 4000, "message": "Invalid Client ID"}})]}], [PLAY, OFF]),
    "handshake refused without reasons": ([{"handshake": [frame(FRAME, {"evt": "ERROR"})]}], [PLAY]),
    "handshake closed": ([{"handshake": [frame(CLOSE, {"code": 4004, "message": "Rate limited"}), 0.3, "close"]}], [PLAY]),
    "activity refused": ([{"handshake": [READY], "activity": [refusal({"code": 4002, "message": "Invalid activity"})]}], [PLAY]),
    "activity refused without a nonce": ([{"handshake": [READY], "activity": [refusal({"message": "No"}, None)]}], [PLAY]),
    "closed without a word": ([{"handshake": [READY], "activity": ["close"]}], [PLAY]),
    "closed with a code": ([{"handshake": [READY], "activity": [frame(CLOSE, {}), 0.3, "close"]}], [PLAY]),
    "not JSON": ([{"handshake": [frame(FRAME, b"{nope")]}], [PLAY]),
    "too large": ([{"handshake": [struct.pack("<II", 1, 1024 * 1024 + 1)]}], [PLAY]),
    "large": ([{"handshake": [frame(FRAME, {"evt": "x" * 1000000}), READY], "activity": [DONE]}], [PLAY]),
    "unknown opcode": ([{"handshake": [frame(9, {})]}], [PLAY]),
    "restored after a close": ([{"handshake": [READY], "activity": [DONE, 0.1, frame(CLOSE, {"code": 1000}), 0.2, "close"]}, GOOD],
                               [PLAY, {"pause": 1800}, PLAY, OFF]),
    "retried until accepted": ([{"handshake": ["close"]}, {"handshake": [READY], "activity": [refusal({})]}, GOOD], [PLAY, {"pause": 2500}, PLAY]),
    "silent": ([{"handshake": [READY]}, GOOD], [PLAY, {"pause": 2600}, PLAY]),
}


def compare(run, rust, blood):
    failed = False
    for name, (plans, steps) in SCENARIOS.items():
        results = []
        for program in (rust, blood):
            with tempfile.TemporaryDirectory(dir=None if os.name == "nt" else "/tmp") as directory:
                server = Server(directory, plans) if plans else None
                answers = run(program, {"directory": directory, "steps": steps})
                if server:
                    time.sleep(0.1)
                    server.stop()
                results.append((answers.splitlines(), server and server.seen))
        same = results[0] == results[1]
        failed |= not same
        print(f"Discord, {name}: {'equal' if same else 'DIFFERENT'}")
        if not same:
            print(f"  rust  {results[0]}\n  blood {results[1]}")
    return failed
