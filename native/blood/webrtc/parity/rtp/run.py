"""Builds both sides, makes the cases, and compares every answer. `run.py bench` times them instead."""
import argparse, random, re, shutil, struct, subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
BLOOD = HERE.parents[2]
VENDOR = BLOOD.parent / "opennow-streamer/vendor/str0m"
STR0M = HERE / "target/str0m"


def prepare():
    shutil.rmtree(STR0M, ignore_errors=True)
    shutil.copytree(VENDOR, STR0M)
    for f in [STR0M / "src/lib.rs", *STR0M.glob("src/rtp/**/*.rs"), *STR0M.glob("src/util/**/*.rs")]:
        s = f.read_text()
        if f.name != "lib.rs":
            s = re.sub(r"pub\((crate|super)\)", "pub", s)
        else:
            s = re.sub(r'^mod (rtp_|util);', r"pub mod \1;", s, flags=re.M)
            s = s.replace("#![deny(missing_docs)]", "").replace("#![forbid(unsafe_code)]", "")
        if f.match("rtp/rtcp/mod.rs"):
            s = s.replace("pub use twcc::{", "pub use twcc::{Delta, PacketChunk, PacketStatus, ")
        f.write_text(s)


def build():
    prepare()
    subprocess.run(["cargo", "build", "--release", "--quiet", "--manifest-path", HERE / "rust/Cargo.toml", "--target-dir", HERE / "target"], check=True)
    subprocess.run(["blood", "build", "webrtc.parity.main", "--release", "-o", HERE / "target/blood"], cwd=BLOOD, check=True)


RUST = [HERE / "target/release/rtp-parity"]
BLOOD_SIDE = [HERE / "target/blood", "rtp"]


def answers(program, lines):
    r = subprocess.run(program, input="\n".join(lines) + "\n", capture_output=True, text=True)
    out = r.stdout.splitlines()
    if len(out) != len(lines):
        raise SystemExit(f"{program[0]} stopped after {len(out)} of {len(lines)} cases: {r.stderr[-2000:]}")
    return out


def same(a, b):
    """Rust converts NTP times through f64, so those alone may differ, by less than a microsecond."""
    if a == b:
        return True
    split = re.compile(r"ntp=(\d+)")
    x, y = split.findall(a), split.findall(b)
    return split.sub("", a) == split.sub("", b) and len(x) == len(y) and all(abs(int(p) - int(q)) < 1000 for p, q in zip(x, y))


rng = random.Random(827)
R = rng.randrange


def raw(n):
    return rng.randbytes(n)


def spoil(b):
    b = bytearray(b)
    for _ in range(R(4)):
        if b:
            b[R(len(b))] = rng.choice([0, 1, 0x7F, 0x80, 0xFF, R(256)])
    if R(3) == 0:
        b = b[: R(len(b) + 1)]
    if R(8) == 0:
        b += raw(R(12))
    return bytes(b)


def hx(b):
    return b.hex() or "-"


URIS = re.findall(r'"((?:urn|http)[^"]+)" =>', (BLOOD / "webrtc/rtp/ext.blood").read_text())


def some_map():
    k = R(6)
    if k < 2:
        return "std"
    if k == 2:
        return "none"
    ids = rng.sample(range(1, 17), 1 + R(16)) if R(2) else rng.sample(range(1, 15), 1 + R(14))
    return ",".join(f"{i}={rng.choice(URIS)}" for i in ids)


def extension(two):
    out = b""
    for _ in range(R(9)):
        i, n = 1 + R(16), R(17)
        if R(2):
            n = rng.choice([1, 2, 3, 4, 8, 13, 16])
        body = raw(n) if R(2) else bytes(rng.choice(b"abcXYZ019 -_") for _ in range(n))
        if two:
            out += bytes([i, n]) + body
        elif n:
            out += bytes([(i & 15) << 4 | (n - 1)]) + body
        out += bytes(R(3))
    return out + bytes(-len(out) % 4)


def rtp(payload=None):
    cc = rng.choice([0, 0, 0, R(16)])
    ext, pad = R(4) > 0, R(4) == 0
    b = bytes([0x80 | pad << 5 | ext << 4 | cc, R(256)]) + raw(10 + 4 * cc)
    if ext:
        two = R(2)
        e = extension(two)
        b += struct.pack(">HH", 0x1000 | R(16) if two else 0xBEDE, len(e) // 4) + e
    b += raw(R(40)) if payload is None else payload
    if pad:
        n = 1 + R(20)
        b += bytes(n - 1) + bytes([n])
    return b


def fb(kind, fmt, body):
    pad = -len(body) % 4
    if pad:
        body += bytes(pad - 1) + bytes([pad])
    return struct.pack(">BBH", 0x80 | (pad > 0) << 5 | fmt, kind, len(body) // 4) + body


def blocks():
    return b"".join(raw(24) for _ in range(rng.choice([0, 1, 1, 2, 5, 31])))


def ssrc():
    return struct.pack(">I", rng.choice([1, 2, 3, R(1 << 32)]))


def ntp():
    return struct.pack(">II", rng.choice([R(1 << 32), 2_208_988_800 + R(2_085_000_000), 2_208_988_800 + R(2_085_000_000)]), R(1 << 32))


def sdes():
    out = b""
    n = 1 + R(4)
    for _ in range(n):
        c = ssrc()
        for _ in range(R(4)):
            t = bytes(rng.choice(b"abcxyz") for _ in range(rng.choice([0, 1, 5, 16, R(256)])))
            if R(8) == 0:
                t = raw(len(t))
            c += bytes([1 + R(14), len(t)]) + t
        out += c + bytes(4 - len(c) % 4)
    return fb(202, n, out)


def twcc_body(base=None, small=False):
    count, chunks, statuses = 0, b"", []
    for _ in range(1 + R(4)):
        k = R(3)
        if k == 0:
            st, n = R(3), 1 + R(12 if small else 40)
            chunks += struct.pack(">H", st << 13 | n)
            statuses += [st] * n
        elif k == 1:
            v = R(1 << 14)
            chunks += struct.pack(">H", 0x8000 | v)
            statuses += [v >> (13 - i) & 1 for i in range(14)]
        else:
            s = [R(3) for _ in range(7)]
            chunks += struct.pack(">H", 0xC000 | sum(x << (12 - 2 * i) for i, x in enumerate(s)))
            statuses += s
    deltas = b"".join(raw(s) for s in statuses)
    count = len(statuses) - R(3)
    head = struct.pack(">HH", R(1 << 16) if base is None else base & 0xFFFF, max(count, 0))
    return raw(4) + ssrc() + head + bytes([0, 0, R(256), R(256)]) + chunks + deltas


def packet():
    k = R(11)
    if k == 0:
        return fb(200, R(32), ssrc() + ntp() + raw(12) + blocks())
    if k == 1:
        return fb(201, R(32), ssrc() + blocks())
    if k == 2:
        return sdes()
    if k == 3:
        n = R(32)
        return fb(203, n, b"".join(ssrc() for _ in range(n)))
    if k == 4:
        return fb(205, 1, ssrc() + ssrc() + raw(4 * rng.choice([1, 2, 10, 31, 40])))
    if k == 5:
        return fb(206, 1, ssrc() + ssrc())
    if k == 6:
        return fb(206, 4, ssrc() + bytes(4) + b"".join(ssrc() + bytes([R(256), 0, 0, 0]) for _ in range(1 + R(35))))
    if k == 7:
        return fb(205, 15, twcc_body())
    if k == 8:
        n = R(5)
        return fb(206, 15, ssrc() + bytes(4) + b"REMB" + bytes([n]) + raw(3) + b"".join(ssrc() for _ in range(n)))
    if k == 9:
        return fb(206, 15, ssrc() + ssrc() + raw(R(40)))
    b = b""
    for _ in range(R(4)):
        if R(2):
            b += bytes([4, 0, 0, 2]) + ntp()
        else:
            n = R(5)
            b += struct.pack(">BBH", 5, 0, 3 * n) + raw(12 * n)
    return fb(207, R(32), ssrc() + b)


def packet_with_ssrc():
    return fb(206, 1, ssrc() + ssrc())


def datagram():
    return b"".join(packet() for _ in range(1 + R(4)))


def receive():
    seq, at, ops = R(1 << 17), 9_000_000 + R(10_000_000), []
    for _ in range(1 + R(60)):
        k = R(12)
        if k == 0:
            ops.append(f"b{rng.choice([20, 28, 32, 43, 100, 300, 1000, 1200, 10_000, 10_001, 20 + R(200)])}")
        elif k == 1:
            ops.append("l")
        else:
            seq += rng.choice([1, 1, 1, 1, 1, 2, 3, 15, 0, -1, -2, -5, R(9000) if R(20) == 0 else 1])
            at += rng.choice([R(2000), R(2000), 250 * R(300), R(70_000), -R(5000), R(9_000_000) if R(10) == 0 else 0])
            seq, at = max(seq, 0), max(at, 0)
            ops.append(f"u{seq}:{at}")
    return f"T {rng.choice([0, 3, 100, 1000])} " + " ".join(ops + ["b1200", "l", "b1200"])


def send():
    keep, seq, at, ops = rng.choice([5, 25, 1000]), R(1 << 17), 1_000_000, []
    for _ in range(1 + R(6)):
        for _ in range(R(60)):
            ops.append(f"r{seq}:{at}")
            seq, at = seq + 1, at + R(3000)
        at += R(50_000)
        body = twcc_body(seq - R(80), True)
        if R(6) == 0:
            body = spoil(body)
        ops.append(f"a{at}:{hx(body)}")
        ops.append(f"l{R(2_000_000)}:{at + R(1000)}")
    return f"S {keep} " + " ".join(ops)


def counter():
    p = rng.choice([None, R(300), R(1 << 17), R(1 << 34), R(1 << 63), (1 << 64) - 1 - R(1 << 17)])
    return f"X {'-' if p is None else p} {rng.choice([R(1 << 32), R(1 << 16), 0xFFFFFFFF, 0])}"


def cases(n):
    out = []
    for _ in range(n):
        b = rtp()
        out.append(f"H {some_map()} {some_map()} {1_900_000_000_000_000_000 + R(10**12)} {hx(b if R(2) else spoil(b))}")
        d = [datagram() for _ in range(1 + R(3))]
        if R(2):
            d = [spoil(x) for x in d]
        out.append(f"C {rng.choice([64, 128, 300, 1128, 1128, 1200])} " + " ".join(map(hx, d)))
        out.append(counter())
        out.append(f"N {65536 + R(1 << 40)} {R(1 << 16)} {R(1 << 16)}")
        out.append(f"M {some_map()} {rng.choice(['audio', 'video'])} " + " ".join(some_map() for _ in range(1 + R(4))))
        out.append(receive())
        out.append(send())
    return out


KEY_LEN = {1: 60, 7: 56, 8: 88}


def seal_cases(n):
    """Packets to protect, for each profile and side."""
    groups = []
    for profile in KEY_LEN:
        for left in (0, 1):
            lines = [f"K {profile} {left} {raw(KEY_LEN[profile]).hex()}"]
            for _ in range(n):
                index = rng.choice([R(1 << 16), R(1 << 34), R(1 << 48)])
                lines.append(f"R {index} {hx(rtp(raw(rng.choice([0, 1, 15, 16, 17, 1100, R(1300)]))))}")
                lines.append(f"V {hx(datagram() + packet_with_ssrc())}")
            groups.append(lines)
    return groups


def open_cases(group, sealed):
    """What came out of `group`, whole and spoiled, to open again under the same keys."""
    out = [group[0]]
    for line, s in zip(group[1:], sealed[1:]):
        if s in ("none", "panic", "-"):
            continue
        b, w = bytes.fromhex(s), line.split(" ")
        for x in (b, spoil(b), b[: R(len(b) + 1)], b[: R(45)]):
            out.append(f"U {w[1]} {hx(x)}" if w[0] == "R" else f"Q {hx(x)}")
        if w[0] == "R":
            out.append(f"U {int(w[1]) ^ 1 << 16} {hx(b)}")
    return out


class Tally:
    def __init__(self):
        self.count, self.panics, self.bad, self.opened = {}, {}, [], 0

    def add(self, lines):
        rust, blood = answers(RUST, lines), answers(BLOOD_SIDE, lines)
        for line, a, b in zip(lines, rust, blood):
            k = line[0]
            self.count[k] = self.count.get(k, 0) + 1
            self.opened += a.startswith("open:")
            if a == "panic":
                self.panics.setdefault(k, []).append((line, b))
            elif not same(a, b):
                self.bad.append((line, a, b))
        return rust, blood


def compare(n):
    t = Tally()
    t.add(cases(n))
    for g in seal_cases(n):
        rust, blood = t.add(g)
        # Each side opens what the other sealed.
        t.add(open_cases(g, blood))
        t.add(open_cases(g, rust))
    print("cases", t.count, "opened", t.opened)
    print("Rust panics", {k: len(v) for k, v in t.panics.items()})
    (HERE / "out").mkdir(exist_ok=True)
    (HERE / "out/panics.txt").write_text("".join(f"{l}\n  blood: {b}\n" for v in t.panics.values() for l, b in v))
    (HERE / "out/different.txt").write_text("".join(f"{l}\n  rust:  {a}\n  blood: {b}\n" for l, a, b in t.bad))
    print("different", len(t.bad), {k: sum(1 for x in t.bad if x[0][0] == k) for k in t.count if any(x[0][0] == k for x in t.bad)})
    return not t.bad


def bench(rounds, runs):
    """Alternates the two programs on one core, over 1200-byte video packets as Chrome sends them."""
    ext = bytes.fromhex("bede0003") + bytes([0x22, 1, 2, 3, 0x31, 0, 7, 0x40, 0x30, 0, 0, 0])
    for profile, name in ((7, "AES-128-GCM"), (8, "AES-256-GCM"), (1, "AES128_CM_SHA1_80")):
        lines = [f"K {profile} 1 {raw(KEY_LEN[profile]).hex()}"]
        for i in range(500):
            head = struct.pack(">BBHII", 0x90, 96, i, 90_000 + i, 1234)
            lines.append(f"R {i} {(head + ext + raw(1172)).hex()}")
        sealed = answers(RUST, lines)
        text = "\n".join([lines[0]] + [f"U {i} {s}" for i, s in enumerate(sealed[1:])]) + "\n"
        got = {"rust": [], "blood": []}
        for i in range(runs):
            order = [("rust", RUST), ("blood", BLOOD_SIDE)]
            for who, program in order if i % 2 else reversed(order):
                r = subprocess.run(["taskset", "-c", "2", *program, "bench", str(rounds)], input=text, capture_output=True, text=True, check=True)
                w = r.stdout.split()
                got[who].append(dict(zip(w[::2], w[1::2])))
        assert len({x["sum"] for v in got.values() for x in v}) == 1, "the two sides computed different sums"
        for key in ("parse_ns", "open_ns"):
            row = {who: sorted(float(x[key]) for x in v) for who, v in got.items()}
            print(name, key, *(f"{who} min {v[0]:.1f} median {v[len(v) // 2]:.1f} max {v[-1]:.1f}" for who, v in row.items()), sep="  ")
        print(name, "Blood heap allocations: parse", got["blood"][0]["parse_allocs"], "open", got["blood"][0]["open_allocs"])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("mode", choices=["compare", "bench"], nargs="?", default="compare")
    p.add_argument("--cases", type=int, default=3000)
    p.add_argument("--seed", type=int, default=827)
    p.add_argument("--no-build", action="store_true")
    o = p.parse_args()
    rng.seed(o.seed)
    if not o.no_build:
        build()
    if o.mode == "bench":
        bench(200, 11)
    else:
        raise SystemExit(0 if compare(o.cases) else 1)
