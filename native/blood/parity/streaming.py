"""Whole NVST sessions on both builds: from the packet that completes a picture to the decoded picture, input delay, CPU, memory.

Usage: streaming.py RUST_LIBRARY BLOOD_LIBRARY PEER WORK OUTPUT.json [--backend software] [--codecs H264,H265,AV1]
       [--sizes 1920x1080@60] [--loss 0,1] [--seconds 20] [--rounds 5] [--mbps 40]

The server is the stand-in seat of streamer_ffi/host and PEER is nvst-peer-probe from Qt's build. Each session runs in a
process of its own, on a Vulkan device the library makes. The two builds take turns, and get the same sealed packets.
Needs ffmpeg with libx264, libx265 and libsvtav1, openssl, a C compiler, and the cryptography package.
"""
import argparse
import json
import multiprocessing
import os
import pickle
import random
import re
import statistics
import struct
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
SEAT = HERE.parent / "streamer_ffi/host"
HEADERS = HERE.parents[1] / "opennow-streamer/crates/opennow-streamer-ffi/include"
TYPED = re.compile(r"DATA \S+ 060230000000002c0e00000000000012(\S*)")


def encode(codec, size, fps, seconds, mbps):
    """Access units of a noisy moving test picture, with a key frame every two seconds, as (bytes, is a key frame)."""
    rate = f"{mbps * 1000}k"
    limits = ["-b:v", rate, "-g", str(fps * 2)]
    coder = {
        "H264": ["libx264", "-preset", "veryfast", "-tune", "zerolatency", *limits, "-maxrate", rate, "-bufsize", f"{mbps * 1000 // 10}k", "-x264-params", "aud=1:scenecut=0:slices=4", "-f", "h264"],
        "H265": ["libx265", "-preset", "ultrafast", "-tune", "zerolatency", *limits, "-maxrate", rate, "-bufsize", f"{mbps * 1000 // 10}k", "-x265-params", "aud=1:scenecut=0:log-level=none:repeat-headers=1", "-f", "hevc"],
        "AV1": ["libsvtav1", "-preset", "10", *limits, "-svtav1-params", "pred-struct=1:rc=2:scd=0", "-f", "ivf"],
    }[codec]
    made = subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"testsrc2=size={size}:rate={fps},noise=alls=10:allf=t", "-frames:v", str(fps * seconds), "-pix_fmt", "yuv420p", "-c:v", *coder, "-"],
                          stdout=subprocess.PIPE, check=True, env={**os.environ, "SVT_LOG": "0"}).stdout
    if codec == "AV1":
        units, at = [], 32
        while at < len(made):
            length = struct.unpack_from("<I", made, at)[0]
            units.append(made[at + 12:at + 12 + length])
            at += 12 + length
        return [(unit, number % (fps * 2) == 0) for number, unit in enumerate(units)]
    delimiter, key = {"H264": (rb"\0\0\0\x01\x09", rb"\0\0\x01[\x05\x25\x45\x65]"), "H265": (rb"\0\0\0\x01\x46\x01", rb"\0\0\x01[\x20-\x2b]")}[codec]
    starts = [m.start() for m in re.finditer(delimiter, made)] + [len(made)]
    return [(made[a:b], re.search(key, made[a:b]) is not None) for a, b in zip(starts, starts[1:])]


def sealed(work, case, options):
    """Every picture as (packets, the packet with which it can be decoded), without the lost ones. Kept between runs."""
    codec, size, fps, loss = case
    kept = work / f"{codec}-{size}-{fps}-{loss}-{options.seconds}-{options.mbps}.packets"
    if not kept.exists():
        units = encode(codec, size, fps, options.seconds, options.mbps)
        assert len(units) == fps * options.seconds, f"{len(units)} pictures"
        import video
        video.FPS = fps
        sender, chance, pictures = video.Video("127.0.0.1"), random.Random(1), []
        for unit, key in units:
            out, complete, block, needed, have = [], 0, -1, 0, 0
            for data, packet in sender.packets(unit, key):
                block_data = struct.unpack_from("<I", packet, 28)[0]
                shard, needed_here = block_data >> 12 & 1023, block_data >> 22
                if shard == 0:
                    have, needed = 0, needed_here
                if chance.random() * 100 < loss:
                    continue
                have += 1
                if have == needed:
                    complete = len(out)
                out.append(packet)
            pictures.append((out, complete))
        kept.write_bytes(pickle.dumps(pictures))
    return pickle.loads(kept.read_bytes())


def send(connection, socket, client, pictures, fps):
    """A process of its own, so that sending is on time. Answers when each picture's completing packet left.

    A picture goes out at 400 Mbps, because a server paces too and one burst would overflow the client's socket."""
    left = []
    began = time.monotonic() + 0.2
    for number, (packets, complete) in enumerate(pictures):
        due = began + number / fps
        time.sleep(max(0, due - time.monotonic()))
        for at, packet in enumerate(packets):
            if at % 8 == 0:
                time.sleep(max(0, due + at * 25e-6 - time.monotonic()))
            if at == complete:
                left.append(time.monotonic_ns())
            socket.sendto(packet, client)
    connection.send(left)


def session(library, case, options, work):
    """One session, in the process that seat.sh's mount wraps."""
    codec, size, fps, _ = case
    pictures = sealed(work, case, options)
    sys.argv = ["seat.py", library, options.peer, str(work / "seat.pem"), str(work / "seat.key"), "video"]
    import seat
    import video
    lines, changed = [], threading.Condition()
    host = subprocess.Popen([work / "host", work / "native.log"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def read():
        for line in host.stdout:
            with changed:
                lines.append(line if line[0] == "!" else json.loads(line))
                changed.notify_all()
    threading.Thread(target=read, daemon=True).start()

    def tell(line):
        host.stdin.write(line + "\n")
        host.stdin.flush()

    def wait(found, seconds=20):
        with changed:
            assert changed.wait_for(lambda: any(map(found, lines)), seconds), lines[-5:]
            return next(l for l in reversed(lines) if found(l))

    def order(name):
        before = sum(isinstance(l, str) and l.startswith("!" + name) for l in lines)
        tell("!" + name)
        with changed:
            assert changed.wait_for(lambda: sum(isinstance(l, str) and l.startswith("!" + name) for l in lines) > before, 20)
        return wait(lambda l: isinstance(l, str) and l.startswith("!" + name))

    def ask(id, **command):
        tell(json.dumps({"id": id, **command}))
        return wait(lambda l: isinstance(l, dict) and l.get("id") == id, 40)

    def spent():
        first, *threads = order("usage").removeprefix("!usage ").strip().split("\t")
        return int(first.split("=")[1]), dict(t.rsplit("=", 1) for t in threads)

    assert wait(lambda l: isinstance(l, str) and l.startswith("!graphics")).strip() == "!graphics 0"
    bound = ask("bind", type="nvst-bind")
    typed = []

    class Peer(seat.MediaPeer):
        def read(self):
            for line in self.process.stdout:
                at = time.monotonic_ns()
                if TYPED.match(line):
                    typed.append((at, TYPED.match(line).group(1)))
                    continue
                with self.changed:
                    self.lines.append(line.strip())
                    self.changed.notify_all()
    peer, sender = Peer(bound), video.Video(seat.HOST)
    server = seat.Seat(peer.fingerprint, sender.port)
    context = {"session": {"sessionId": "seat-session-id", "serverIp": "127.0.0.1", "iceServers": [], "rtspsEndpoints": [f"rtsps://127.0.0.1:{server.port}"],
                           "mediaConnectionInfo": {"ip": seat.HOST, "port": seat.MEDIA_PORT, "usage": 17}, "connectionInfo": [{"ip": seat.HOST, "port": seat.MEDIA_PORT, "usage": 17}],
                           "networkTest": {"measuredDatagramBytes": 1300}},
               "settings": {"transportMode": "nvst", "codec": codec, "resolution": size, "fps": fps, "maxBitrateMbps": 100, "nativeVideoBackend": options.backend, "microphoneMode": "disabled"},
               "shortcuts": {}}
    started = ask("start", type="start", context=context)
    assert started["type"] == "ok", started
    wait(lambda l: isinstance(l, dict) and l["type"] == "input-ready")
    assert sender.pinged.wait(10)
    ours, theirs = multiprocessing.get_context("fork").Pipe()
    process = multiprocessing.get_context("fork").Process(target=send, args=(theirs, sender.socket, sender.client, pictures, fps))
    before, began = spent(), time.monotonic()
    process.start()
    tell(f"!type {options.seconds * 40} 25000")
    left = ours.recv()
    memory = {k: int(v.split()[0]) for k, v in (l.split(":", 1) for l in Path(f"/proc/{host.pid}/smaps_rollup").read_text().splitlines()[1:])}
    peak = int(re.search(r"VmHWM:\s+(\d+)", Path(f"/proc/{host.pid}/status").read_text()).group(1))
    threads = len(os.listdir(f"/proc/{host.pid}/task"))
    time.sleep(0.3)
    after, lasted = spent(), time.monotonic() - began
    pressed = [int(k) for k in wait(lambda l: isinstance(l, str) and l.startswith("!keys")).split()[1:]]
    count, *shown = order("pictures").split()[1:]
    process.join()
    ask("stop", type="stop", reason="done")
    peer.end()
    tell("!quit")
    host.wait(10)
    errors = [l for l in lines if isinstance(l, dict) and (l["type"] == "error" or l.get("event") in ("decoder-error", "backend-fallback"))]
    seen = {int(p): int(at) for p, at in (s.split(":") for s in shown)}
    delays = [(seen[number + 1] - at) / 1e6 for number, at in enumerate(left) if number + 1 in seen]
    # FFmpeg's threads take the name of the decoder thread that starts them.
    decoding = sum(int(v) - int(before[1].get(k, 0)) for k, v in after[1].items() if k.startswith(("av:", "opennow-linux-v")))
    # The seat sees every key in order, so the n-th arrival belongs to the n-th press unless one is missing.
    typing = [(arrived - pressed_at) / 1e6 for (arrived, _), pressed_at in zip(typed, pressed)] if len(typed) == len(pressed) else []
    return {"pictures": len(left), "announced": int(count), "seen": len(delays), "delays_ms": delays,
            "keys": len(pressed), "arrived": len(typed), "typing_ms": typing,
            "cpu_ms": (after[0] - before[0]) / 1e6, "decoder_threads_cpu_ms": decoding / 1e6, "lasted_s": lasted,
            "threads_cpu_ms": {k: (int(v) - int(before[1].get(k, 0))) / 1e6 for k, v in after[1].items()},
            "rss_kb": memory["Rss"], "pss_kb": memory["Pss"], "private_kb": memory["Private_Clean"] + memory["Private_Dirty"], "peak_rss_kb": peak, "threads": threads, "errors": errors}


def prepare(work, libraries):
    work.mkdir(parents=True, exist_ok=True)
    if not (work / "seat.pem").exists():
        def openssl(*arguments):
            subprocess.run(["openssl", *arguments], cwd=work, check=True, stderr=subprocess.DEVNULL)
        key = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes"]
        (work / "names").write_text("subjectAltName=IP:127.0.0.1")
        openssl("req", "-x509", *key, "-days", "30", "-subj", "/CN=Stand-in seat authority", "-keyout", "authority.key", "-out", "authority.pem")
        openssl("req", *key, "-subj", "/CN=127.0.0.1", "-keyout", "seat.key", "-out", "seat.csr")
        openssl("x509", "-req", "-in", "seat.csr", "-CA", "authority.pem", "-CAkey", "authority.key", "-days", "30", "-extfile", "names", "-out", "seat.pem")
    (work / "silent.conf").write_text("pcm.!default { type null }\nctl.!default { type null }\n")
    system = Path("/etc/ssl/certs/ca-certificates.crt").resolve()
    (work / "roots.crt").write_bytes(system.read_bytes() + (work / "authority.pem").read_bytes())
    subprocess.run(["cc", "-O2", "-I", HEADERS, HERE / "streaming_host.c", "-L", Path(libraries["rust"]).parent, "-lopennow_streamer_ffi", "-lvulkan", "-lpthread", "-o", work / "host"], check=True)
    return system


def summary(runs):
    delays = sorted(d for r in runs for d in r["delays_ms"])
    typing = sorted(d for r in runs for d in r["typing_ms"])
    middle = lambda key: statistics.median(r[key] for r in runs)
    at = lambda part, of=delays: round(of[min(len(of) - 1, int(len(of) * part))], 3) if of else None
    return {"pictures": sum(r["pictures"] for r in runs), "seen": sum(r["seen"] for r in runs), "p50_ms": at(0.5), "p95_ms": at(0.95), "p99_ms": at(0.99),
            "keys": f"{sum(r['arrived'] for r in runs)}/{sum(r['keys'] for r in runs)}", "key_p50_ms": at(0.5, typing), "key_p99_ms": at(0.99, typing),
            "cpu_percent": round(statistics.median(r["cpu_ms"] / r["lasted_s"] / 10 for r in runs), 2),
            "cpu_percent_without_decoder_threads": round(statistics.median((r["cpu_ms"] - r["decoder_threads_cpu_ms"]) / r["lasted_s"] / 10 for r in runs), 2),
            "pss_mb": round(middle("pss_kb") / 1024, 1), "private_mb": round(middle("private_kb") / 1024, 1), "threads": middle("threads"), "errors": sum(len(r["errors"]) for r in runs)}


def main():
    parser = argparse.ArgumentParser()
    for name in ("rust", "blood", "peer", "work", "output"):
        parser.add_argument(name)
    parser.add_argument("--backend", default="software")
    parser.add_argument("--codecs", default="H264,H265")
    parser.add_argument("--sizes", default="1920x1080@60")
    parser.add_argument("--loss", default="0,1")
    parser.add_argument("--seconds", type=int, default=20)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--mbps", type=int, default=40)
    parser.add_argument("--session", help=argparse.SUPPRESS)
    options = parser.parse_args()
    sys.path.insert(0, str(SEAT))
    work = Path(options.work).resolve()
    libraries = {side: str(Path(getattr(options, side)).resolve()) for side in ("rust", "blood")}
    options.peer = str(Path(options.peer).resolve())
    if options.session:
        side, *case = json.loads(options.session)
        print(json.dumps(session(libraries[side], case, options, work)))
        return
    system = prepare(work, libraries)
    cases = [(codec, size.split("@")[0], int(size.split("@")[1]), float(loss)) for codec in options.codecs.split(",") for size in options.sizes.split(",") for loss in options.loss.split(",")]
    results = {}
    for case in cases:
        sealed(work, case, options)
    for number in range(options.rounds):
        for case in cases:
            for side in ("rust", "blood") if number % 2 == 0 else ("blood", "rust"):
                environment = {**os.environ, "ALSA_CONFIG_PATH": str(work / "silent.conf"), "LD_LIBRARY_PATH": str(Path(libraries[side]).parent)}
                done = subprocess.run(["unshare", "-rm", "bash", "-c", 'mount --bind "$1" "$2" && shift 2 && exec "$@"', "_", work / "roots.crt", system,
                                       sys.executable, __file__, *sys.argv[1:], "--session", json.dumps([side, *case])], stdout=subprocess.PIPE, text=True, env=environment)
                name = f"{case[0]} {case[1]} {case[2]} fps, {case[3]:g}% lost"
                if done.returncode:
                    print(f"{name}: {side} failed", file=sys.stderr)
                    continue
                results.setdefault(name, {"rust": [], "blood": []})[side].append(json.loads(done.stdout.splitlines()[-1]))
                print(name, side, summary(results[name][side][-1:]), file=sys.stderr, flush=True)
    Path(options.output).write_text(json.dumps({"options": {k: v for k, v in vars(options).items() if k != "session"}, "summary": {n: {s: summary(r) for s, r in sides.items() if r} for n, sides in results.items()}, "runs": results}))
    for name, sides in results.items():
        for side, runs in sides.items():
            if runs:
                print(f"{name:32}{side:6}", summary(runs))


if __name__ == "__main__":
    main()
