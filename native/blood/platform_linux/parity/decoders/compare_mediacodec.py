#!/usr/bin/env python3
"""Runs the Rust and the Blood MediaCodec client against the same scripted bridge and compares what they
print and every byte they send. Usage: compare_mediacodec.py RUST BLOOD [DAMAGED_REPLIES]"""
import concurrent.futures
import os
import random
import socket
import struct
import subprocess
import sys
import tempfile
import threading

W, H = 16, 8
PROBE, OPEN, SUBMIT, POLL, DRAIN, CLOSE = range(1, 7)
CAPABILITY, OPENED, RESULT, CLOSED, ERROR = 101, 102, 103, 104, 199
SILENCE = object()
HANG_UP = object()


def message(kind, payload=b"", magic=0x44444D43, version=1, size=None):
    return struct.pack(">IIII", magic, version, kind, len(payload) if size is None else size) + payload


def name(text=b"c2.qti.avc.decoder", hardware=1, software=0, size=None):
    return struct.pack(">III", hardware, software, len(text) if size is None else size) + text


def picture(pts, luma=W * H, chroma=W * H // 2):
    body = bytes((pts + i) % 256 for i in range(luma + chroma))
    return struct.pack(">QII", pts, luma, chroma) + body


def result(status=0, *pictures, count=None):
    return message(RESULT, struct.pack(">II", status, len(pictures) if count is None else count) + b"".join(pictures))


def error(code, text=b"the codec said no"):
    return message(ERROR, struct.pack(">I", code) + text)


OK = message(OPENED, name())
BYE = message(CLOSED)
HEAD = f"mediacodec h264 {W} {H} limited SOCKET"


def unit(pts, key="key", data="000001650102"):
    return f"unit {pts} {key} {data}"


def fixed_cases():
    """(name, commands, replies). The last reply repeats when it is in a list of its own."""
    yield "session", [HEAD, unit(5), unit(9, "delta"), "poll", "change", "flush", "poll", "close"], [
        OK, result(), result(0, picture(9)), result(0, picture(5)), result(1), BYE]
    yield "full range", [HEAD.replace("limited", "full"), "close"], [OK, BYE]
    yield "probe", ["probe"], [message(CAPABILITY, name())]
    for label, capability in {
        "software": name(software=1), "not hardware": name(hardware=0), "no name": name(b""), "blank name": name(b"  "),
        "control name": name(b"a\nb"), "c1 control name": name("a\u0085b".encode()), "bad utf8 name": name(b"\xff\xfe"),
        "unicode name": name("décodeur".encode()), "long name": name(b"x" * 256), "too long name": name(b"x" * 257),
        "short name": name(size=30), "trailing name": name(size=4), "ideographic space name": name("\u3000".encode()),
    }.items():
        yield f"probe {label}", ["probe"], [message(CAPABILITY, capability)]
        yield f"open {label}", [HEAD, "poll", "close"], [message(OPENED, capability), BYE]
    for label, reply in {
        "magic": message(OPENED, name(), magic=1), "version": message(OPENED, name(), version=2),
        "kind": message(RESULT, name()), "oversized": message(OPENED, b"", size=269), "huge": message(OPENED, b"", size=2**32 - 1),
        "eof in payload": message(OPENED, name()[:9], size=40), "eof": b"",
    }.items():
        yield f"open bad {label}", [HEAD, "poll"], [reply, HANG_UP]
    for code in range(6):
        yield f"open error {code}", [HEAD], [error(code)]
        yield f"unit error {code}", [HEAD, unit(5), unit(6), "poll", "flush", "close"], [OK, error(code), result(), result(), result(1, picture(6)), BYE]
    for label, reply in {"empty": error(4, b""), "short": message(ERROR, b"\0\0"), "bad utf8": error(4, b"\xc3"),
                         "longest": error(4, b"x" * 1024), "too long": error(4, b"x" * 1025)}.items():
        yield f"error {label}", [HEAD, unit(5), "poll", "close"], [OK, reply, result(), BYE]
    for label, reply in {
        "status 3": result(3), "early eos": result(1), "count 3": result(0, *[picture(5)] * 3), "trailing": result(0, picture(5) + b"!"),
        "unknown pts": result(0, picture(6)), "twice": result(0, picture(5), picture(5)), "short luma": result(0, picture(5, luma=W * H - 1)),
        "short chroma": result(0, picture(5, chroma=3)), "negative pts": result(0, picture(2**63)), "missing frame": result(0, count=1),
        "cut frame": message(RESULT, struct.pack(">II", 0, 1) + picture(5)[:40]), "empty": message(RESULT), "poll busy": result(0, picture(5)),
    }.items():
        yield f"unit answered {label}", [HEAD, unit(5), "poll", "close"], [OK, reply, result(2), BYE]
    yield "busy then accepted", [HEAD, unit(5), unit(6), "close"], [
        OK, result(2), result(), result(), result(2, picture(5)), result(), result(0, picture(6)), BYE]
    yield "eos with input left", [HEAD, unit(5), "flush", "poll", "close"], [OK, result(), result(1), result(), BYE]
    yield "after drain", [HEAD, "flush", unit(5), "flush", "close"], [OK, result(1), BYE]
    yield "duplicate and huge pts", [HEAD, unit(5), unit(5), unit(2**63), unit(2**63 - 1), "close"], [OK, result(), result(), BYE]
    yield "empty unit", [HEAD, "unit 1 key ", "close"], [OK, BYE]
    yield "refused close", [HEAD, "close"], [OK, error(4)]
    yield "eof at close", [HEAD, "close"], [OK]
    yield "close with payload", [HEAD, "close"], [OK, message(CLOSED, b"x")]
    yield "dropped", [HEAD, unit(5)], [OK, result(), BYE]
    yield "reopened", [HEAD, unit(5), "close", HEAD, unit(5), "close"], [OK, result(0, picture(5)), BYE]
    yield "silent open", [HEAD], [SILENCE]
    yield "silent unit", [HEAD, unit(5), "poll", "close"], [OK, SILENCE]
    yield "silent poll", [HEAD, unit(5), "poll", "close"], [OK, result(), SILENCE]
    yield "silent close", [HEAD, "close"], [OK, SILENCE]
    yield "always busy", [HEAD, unit(5), "close"], [OK, [result(2), result()]]
    yield "never drained", [HEAD, unit(5), "flush", "close"], [OK, result(), [result()]]
    yield "ledger full", [HEAD, *[unit(n) for n in range(33)], "close"], [OK, [result()]]
    yield "output overdue", [HEAD, unit(5), "sleep 2050", "poll", unit(6), "close"], [OK, result(), result(), BYE]


def damaged_cases(count):
    """One reply of a good session, changed at random."""
    random.seed(23)
    commands = [HEAD, unit(5), unit(9), "poll", "flush", "close"]
    good = [OK, result(), result(0, picture(5)), result(), result(1, picture(9)), BYE]
    for n in range(count):
        replies = list(good)
        at = random.randrange(len(replies))
        reply = bytearray(replies[at])
        kind = random.randrange(4)
        spot = random.randrange(min(len(reply), 48))
        if kind == 0:
            reply[spot] ^= 1 << random.randrange(8)
        elif kind == 1:
            del reply[spot:]
        elif kind == 2:
            reply[spot:spot] = random.randbytes(random.randrange(1, 5))
        else:
            reply[spot] = random.randrange(256)
        rest = replies[at + 1:] if kind != 1 else [HANG_UP] if n % 2 else []
        yield f"damaged {n} (reply {at}, kind {kind}, byte {spot})", commands, replies[:at] + [bytes(reply)] + rest


def read(connection, size):
    data = b""
    while len(data) < size:
        part = connection.recv(size - len(data))
        if not part:
            return None
        data += part
    return data


def serve(listener, scripts, log, scripted):
    """Every connection gets the replies from the start, or its own ones when `scripted`."""
    while True:
        try:
            connection, _ = listener.accept()
        except OSError:
            return
        requests = []
        replies = scripts[min(len(log), len(scripts) - 1)] if scripted else scripts
        log.append(requests)
        with connection:
            at = 0
            try:
                while header := read(connection, 16):
                    payload = read(connection, struct.unpack(">I", header[12:])[0])
                    requests.append(header + (payload or b""))
                    if at >= len(replies):
                        break
                    reply = replies[at]
                    kind = struct.unpack(">I", header[8:12])[0]
                    if isinstance(reply, dict):
                        reply = reply[kind]
                    elif isinstance(reply, list):
                        reply = BYE if kind == CLOSE else reply[1 if kind == POLL and len(reply) > 1 else 0]
                    else:
                        at += 1
                    if reply is not SILENCE:
                        connection.sendall(reply)
                    if at < len(replies) and replies[at] is HANG_UP:
                        break
            except OSError:
                requests.append(b"reset")


def run(program, commands, replies, scripted=False):
    with tempfile.TemporaryDirectory(prefix="mc") as directory:
        path = os.path.join(directory, "bridge")
        listener = socket.socket(socket.AF_UNIX)
        listener.bind(path)
        listener.listen()
        log = []
        thread = threading.Thread(target=serve, args=(listener, replies, log, scripted))
        thread.start()
        script = "\n".join(commands).replace("SOCKET", path) + "\n"
        done = subprocess.run([path if part == "SOCKET" else part for part in program], input=script.encode(), capture_output=True, timeout=60,
                              env={**os.environ, "OPENNOW_MEDIACODEC_SOCKET": path})
        listener.shutdown(socket.SHUT_RDWR)
        thread.join()
        listener.close()
        # How often a waiting client polls depends on the clock.
        sent = [[r for i, r in enumerate(one) if i < 2 or r != one[i - 2] or r != one[i - 1]] for one in log]
        repeats = scripted or any(isinstance(reply, list) for reply in replies)
        return done.returncode, done.stdout.decode(), done.stderr.decode(), [sorted(set(one)) for one in sent] if repeats else sent


def main():
    rust, blood = [sys.argv[1]], [sys.argv[2], "decoders"]
    cases = [*fixed_cases(), *damaged_cases(int(sys.argv[3]) if len(sys.argv) > 3 else 600)]
    failed = 0
    outcomes = {}
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        pairs = [(label, case, pool.submit(run, rust, *case), pool.submit(run, blood, *case)) for label, *case in cases]
        for label, case, theirs, ours in pairs:
            theirs, ours = theirs.result(), ours.result()
            # With a bridge that never stops answering, the deadline passes either during an exchange or
            # between two, and each has its own error. Both programs do both, so wait for the same one.
            if any(isinstance(reply, list) for reply in case[1]):
                for _ in range(20):
                    if theirs == ours:
                        break
                    theirs, ours = run(rust, *case), run(blood, *case)
            for line in theirs[1].splitlines():
                if line.startswith("error"):
                    outcomes[line] = outcomes.get(line, 0) + 1
            if theirs != ours or theirs[0] != 0:
                failed += 1
                print(f"DIFFERENT {label}")
                for one, other in zip(theirs, ours):
                    if one != other:
                        print(f"  rust:  {one!r}\n  blood: {other!r}")
    print(f"{len(cases)} cases, {failed} different, {len(outcomes)} distinct errors seen")
    if "-v" in sys.argv:
        for line, count in sorted(outcomes.items()):
            print(f"{count:5} {line}")
    sys.exit(failed != 0)


if __name__ == "__main__":
    main()
