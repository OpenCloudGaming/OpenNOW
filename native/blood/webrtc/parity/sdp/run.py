#!/usr/bin/env python3
"""Compares the SDP and codec port with str0m on the SDPs of the Rust tests and on random changes of them.

Usage: run.py [--cases N] [--seed N]. Needs cargo and blood; leaves everything it builds in out/.
"""
import argparse, pathlib, random, re, shutil, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
OUT = HERE / "out"
BLOOD = HERE.parents[2]
STREAMER = BLOOD.parent / "opennow-streamer"
LITERAL = re.compile(r'r(#*)"(.*?)"\1|"((?:[^"\\]|\\.)*)"', re.S)
ESCAPES = {"r": "\r", "n": "\n", "t": "\t", "0": "\0", "\\": "\\", '"': '"', "'": "'"}
CARGO = """[package]
name = "sdp-parity"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "sdp-parity"
path = "main.rs"
[dependencies]
str0m = { path = "str0m", default-features = false }
[workspace]
"""


def build():
    shutil.rmtree(OUT / "str0m", ignore_errors=True)
    shutil.copytree(STREAMER / "vendor/str0m", OUT / "str0m")
    shutil.copy(HERE / "driver.rs", OUT / "str0m/src/sdp_parity.rs")
    with open(OUT / "str0m/src/lib.rs", "a") as lib:
        lib.write("\n#[allow(missing_docs)]\npub mod sdp_parity;\n")
    (OUT / "Cargo.toml").write_text(CARGO)
    (OUT / "main.rs").write_text("fn main() { str0m::sdp_parity::main() }\n")
    shutil.copy(STREAMER / "Cargo.lock", OUT / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet", "--manifest-path", OUT / "Cargo.toml"], check=True)
    subprocess.run(["blood", "build", "webrtc.parity.main", "-o", OUT / "blood"], cwd=BLOOD, check=True)


def unescape(body):
    body = re.sub(r"\\\n\s*", "", body)
    return re.sub(r"\\(.)", lambda m: ESCAPES.get(m[1], m[0]), body)


def samples():
    """Every whole SDP and every single `a=` line in the Rust sources, commented ones included."""
    sdps, lines = [], []
    roots = [STREAMER / "vendor/str0m/src", *sorted((STREAMER / "crates").glob("*/"))]
    for path in sorted(p for root in roots for p in root.rglob("*.rs")):
        source = path.read_text()
        joined = re.sub(r'concat!\((.*?)\)', lambda m: '"' + "".join(l[3] or "" for l in LITERAL.finditer(m[1])) + '"' if '"' in m[1] else m[0], source, flags=re.S)
        for m in LITERAL.finditer(joined):
            text = m[2] if m[2] is not None else unescape(m[3] or "")
            text = re.sub(r"\n[ \t]+", "\n", text)
            if text.lstrip().startswith("v=0"):
                sdps.append(text.lstrip())
                sdps.append("\r\n".join(text.split()) if "\n" not in text else re.sub(r"\r?\n", "\r\n", text.lstrip()))
            elif re.match(r"a=|candidate:", text) and len(text) < 400:
                lines.append(re.sub(r"[\r\n].*", "", text if text.startswith("a=") else "a=" + text, flags=re.S))
        for block in re.findall(r"(?:^// ?.*\n)+", source, re.M):
            body = [l[2:].strip() for l in block.splitlines()]
            if "v=0" in body:
                sdps.append("\r\n".join(l for l in body[body.index("v=0"):] if l) + "\r\n")
    return list(dict.fromkeys(sdps)), list(dict.fromkeys(lines))


NUMBERS = "0 1 00 +1 -1 8 9 13 35 72 95 96 97 109 114 127 128 255 256 300 32767 32768 65535 65536 4294967295 4294967296 18446744073709551615 18446744073709551616".split()
CHARS = list(" \t\r\n:;=/,.~*-_#0aZ\0") + ["\r\n", "\u00e9", "\u3000", "\u00a0", "\U0001f600"]
EXTRA = """a=rid:hi send
a=rid:lo recv pt=96,97;max-width=1280;max-height=720
a=rid:q send max-br=100
a=rid:h send pt=96
a=simulcast:send hi;lo
a=simulcast:send hi,~lo;q recv h
a=simulcast:recv ~1;2,3
a=simulcast:recv h send lo
a=ssrc-group:FID 1 2
a=ssrc-group:SIM 1 2 3
a=ssrc:1 cname:x
a=ssrc:2 msid:- track
a=ssrc:3 msid:stream -
a=ssrc:4 MSID:one
a=ssrc:5 cname
a=candidate:1 1 udp 1845494015 198.51.100.100 11100 typ srflx raddr 203.0.113.100 rport 10100 ufrag abc
a=candidate:9 1 tcp 1 fd00:f8aa::4b 9 typ host tcptype so generation 0 network-id 1
a=candidate:9 2 UDP 1 ::ffff:1.2.3.4 9 typ relay raddr ::1 rport 0
a=candidate:9 1 tls 4294967295 1.2.3.4 443 typ prflx tcptype PASSIVE ufrag u
a=candidate:9 1 dccp 1 1.2.3.4 443 typ host
a=candidate:9 1 udp 1 1.2.3.04 443 typ host
a=end-of-candidates
a=ice-lite
a=setup:holdconn
a=setup:active
a=sctp-init:AQID
a=sctp-port:5000
a=max-message-size:0
a=fmtp:96 profile-id=1;tier-flag=0;level-id=93
a=fmtp:96 profile-id=1; tier-flag=1; level-id=96;sprop-max-don-diff=3
a=fmtp:96 level-id=93;profile-id=1;level-id=120
a=fmtp:96 profile-id=300
a=fmtp:96 apt=96
a=fmtp:97 apt=200
a=fmtp:96 0-15
a=fmtp:96 minptime=300;stereo=2;usedtx=1
a=fmtp:96 profile-level-id=123456789a
a=fmtp:96 profile-level-id=4294967295
a=fmtp:96 =;a=;=b
a=extmap:1 urn:example:unknown
a=extmap:0/sendonly urn:ietf:params:rtp-hdrext:toffset attributes here
a=extmap:3 https://aomediacodec.github.io/av1-rtp-spec/#dependency-descriptor-rtp-header-extension
a=extmap-allow-mixed
a=msid-semantic: WMS a b
a=msid-semantic:WMS *
a=msid:one
a=msid:one two three
a=group:LS 0 1
a=group:BUNDLE
a=rtcp-mux-only
a=sendrecv
a=inactive
a=mid:0123456789abcdefghij
a=mid:
a=rtpmap:0 PCMU/8000
a=rtpmap:96 vp8/90000/2
a=rtpmap:96 X/0
a=rtcp-fb:* nack
a=
b=AS:100
b=TIAS:5 6
i=info
c=IN IP4 1.2.3.4""".split("\n")

H264 = "42001f 42e01f 4d001f 64001f 640c1f 42001e 42e034 42000b 4d0032 580a1f f4001f 2c101f 42001 zz 6e001f 7a101f 58c01f 4d801f 420100".split()
CODECS = ["opus/48000/2", "opus/48000", "OPUS/48000/2", "PCMU/8000", "PCMA/8000", "G722/8000", "G722/8000/1", "G722/16000", "CN/8000", "CN/16000",
          "VP8/90000", "VP9/90000", "AV1/90000", "H264/90000", "H264/90000", "H264/90000", "H265/90000", "H266/90000", "h265/90000", "red/90000", "telephone-event/8000"]


def fmtp(rng, codec):
    name = codec.split("/")[0].lower()
    parts = []
    def some(chance, text):
        if rng.random() < chance:
            parts.append(text)
    if name == "opus":
        for key in ["useinbandfec", "usedtx", "stereo", "sprop-stereo"]:
            some(0.4, f"{key}={rng.choice('011')}")
        some(0.5, f"minptime={rng.choice([10, 20, 3])}")
    elif name == "h264":
        some(0.8, f"profile-level-id={rng.choice(H264)}")
        some(0.8, f"packetization-mode={rng.choice('0112')}")
        some(0.5, "level-asymmetry-allowed=1")
    elif name in ("h265", "h266"):
        levels = "93 120 150 153 180 186 94" if name == "h265" else "16 51 64 80 96 99 255 17"
        some(0.8, f"profile-id={rng.choice([1, 1, 1, 2, 17, 0, 257, 300])}")
        some(0.7, f"tier-flag={rng.choice('0001')}")
        some(0.7, f"level-id={rng.choice(levels.split())}")
        some(0.3, f"sprop-max-don-diff={rng.choice([0, 32, 40000])}")
    elif name == "vp9":
        some(0.8, f"profile-id={rng.choice([0, 0, 1, 2, 300])}")
    elif name == "av1":
        for key in ["profile", "level-idx", "tier"]:
            some(0.5, f"{key}={rng.choice([0, 1, 5, 8])}")
    rng.shuffle(parts)
    return ";".join(parts)


def section(rng, mid, crowded):
    """A well-formed m-line with random codecs. With few payload types to choose from they collide."""
    pool = rng.sample(range(96, 128), 6) if crowded else [*range(96, 128), *range(35, 64), 0, 8, 9, 13]
    pts, attrs, main = [], [], []
    for codec in rng.choices(CODECS, k=rng.randint(1, 7)):
        pt = rng.choice(pool)
        if pt in pts:
            continue
        pts.append(pt)
        main.append(pt)
        attrs.append(f"a=rtpmap:{pt} {codec}")
        attrs += [f"a=rtcp-fb:{pt} {fb}" for fb in ["nack", "nack pli", "ccm fir", "goog-remb", "transport-cc", "x"] if rng.random() < 0.4]
        if params := fmtp(rng, codec):
            attrs.append(f"a=fmtp:{pt} {params}")
        if rng.random() < 0.6:
            rtx = rng.choice(pool)
            if rtx not in pts:
                pts.append(rtx)
                attrs += [f"a=rtpmap:{rtx} rtx/90000", f"a=fmtp:{rtx} apt={rng.choice(main)}"]
                if rng.random() < 0.1:
                    attrs.append(f"a=fmtp:{rtx} apt={rng.choice(main)}")
    if rng.random() < 0.2:
        rng.shuffle(attrs)
    port = rng.choice([9, 9, 9, 0])
    head = [f"m={rng.choice(['audio', 'video', 'video'])} {port} UDP/TLS/RTP/SAVPF {' '.join(map(str, pts))}", "c=IN IP4 0.0.0.0", f"a=mid:{mid}"]
    return head + ["a=" + rng.choice(["sendrecv", "sendonly", "recvonly", "inactive"])] + attrs


def composed(rng):
    count = rng.randint(1, 4)
    out = ["v=0", f"o=- {rng.randrange(1 << 64)} 2 IN IP4 127.0.0.1", "s=-", "t=0 0", "a=group:BUNDLE " + " ".join(map(str, range(count)))]
    crowded = rng.random() < 0.4
    for mid in range(count):
        out += section(rng, mid, crowded)
        while rng.random() < 0.3:
            out.append(rng.choice(EXTRA))
    return "\r\n".join(out) + "\r\n"


def mutated(rng, sdps, lines):
    text = rng.choice(sdps)
    for _ in range(rng.choice([1, 1, 1, 2, 3, 6])):
        kind = rng.randrange(9)
        parts = text.split("\r\n")
        at = rng.randrange(len(parts))
        if kind == 0:
            del parts[at]
        elif kind == 1:
            parts.insert(rng.randrange(len(parts)), parts[at])
        elif kind == 2:
            other = rng.randrange(len(parts))
            parts[at], parts[other] = parts[other], parts[at]
        elif kind == 3:
            parts.insert(at + 1, rng.choice(EXTRA + lines))
        elif kind == 4:
            spots = list(re.finditer(r"\d+", parts[at]))
            if spots:
                m = rng.choice(spots)
                parts[at] = parts[at][:m.start()] + rng.choice(NUMBERS) + parts[at][m.end():]
        elif kind == 5:
            other = rng.choice(sdps).split("\r\n")
            parts[at] = rng.choice(other)
        else:
            i = rng.randrange(len(text) + 1)
            if kind == 6:
                text = text[:i] + rng.choice(CHARS) + text[i + rng.randrange(2):]
            elif kind == 7:
                text = text[:i] + text[i + rng.choice([1, 1, 2, 5]):]
            elif rng.random() < 0.3:
                text = text[:i]
            else:
                text = text[:i] + text[i:i + 1].swapcase() + text[i + 1:]
            continue
        text = "\r\n".join(parts)
    return text


def cases(count, seed):
    rng = random.Random(seed)
    sdps, lines = samples()
    base = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\nc=IN IP4 0.0.0.0\r\na=mid:0\r\na=sendrecv\r\na=rtpmap:96 VP8/90000\r\n"
    out = [(1 << 11) - 1, *[]]
    all_codecs = out[0]
    plain = [(all_codecs, s) for s in sdps] + [(all_codecs, base + l + "\r\n") for l in lines + EXTRA]
    plain += [(all_codecs, base.replace("m=", l + "\r\nm=", 1)) for l in lines + EXTRA]
    changed = [(rng.randrange(1 << 11), mutated(rng, sdps + [base], lines)) for _ in range(count)]
    fresh = [(rng.choice([all_codecs, 0x6f0, rng.randrange(1 << 11)]), composed(rng)) for _ in range(count // 2)]
    fresh_changed = [(rng.randrange(1 << 11), mutated(rng, [t for _, t in fresh[:500]], lines)) for _ in range(count // 4)]
    params = [("f", ";".join(fmtp(rng, rng.choice(CODECS)) for _ in range(rng.randint(1, 3)))) for _ in range(count // 10)]
    params += [("f", rng.choice(EXTRA).partition(" ")[2] + rng.choice(CHARS + NUMBERS)) for _ in range(count // 10)]
    print(f"{len(sdps)} SDPs and {len(lines)} lines from the Rust sources")
    return {"as written": plain, "changed": changed, "composed": fresh, "composed and changed": fresh_changed, "fmtp": params}


HASHED = ("tier-flag", "level-id")


def settle(answer, text):
    """Rust keeps these fmtp values in a hash map, so their order differs from run to run."""
    if not any(key in text for key in HASHED):
        return answer
    order = lambda m: m[1] + ";".join(sorted(m[2].split(";"))) + m[3]
    answer = re.sub(r"(a=fmtp:\d+ )(.*?)(\\r\\n)", order, answer)
    return re.sub(r"(fmtp<)(.*?)(>)", order, answer)


def ask_rust(kind, text):
    fed = f"{kind} {text.encode().hex()}\n".encode()
    return subprocess.run([OUT / "target/release/sdp-parity"], input=fed, stdout=subprocess.PIPE).stdout.decode().rstrip("\n")


def stopper(command, fed):
    """The first case the driver does not survive."""
    lines = fed.splitlines(True)
    good, bad = 0, len(lines)
    while bad - good > 1:
        middle = (good + bad) // 2
        done = subprocess.run(command, input=b"".join(lines[good:middle]), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        good, bad = (middle, bad) if done.returncode == 0 else (good, middle)
    kind, _, text = lines[good].decode().strip().partition(" ")
    return kind, bytes.fromhex(text).decode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cases", type=int, default=20000)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--no-build", action="store_true")
    options = parser.parse_args()
    OUT.mkdir(exist_ok=True)
    if not options.no_build:
        build()
    groups = cases(options.cases, options.seed)
    flat = [(name, k, t) for name, group in groups.items() for k, t in group]
    fed = "".join(f"{k} {t.encode().hex()}\n" for _, k, t in flat).encode()
    (OUT / "cases").write_bytes(fed)
    answers = []
    for command in [OUT / "target/release/sdp-parity"], [OUT / "blood", "sdp"]:
        done = subprocess.run(command, input=fed, stdout=subprocess.PIPE)
        answers.append(done.stdout.decode().split("\n")[:-1])
        if done.returncode or len(answers[-1]) != len(flat):
            sys.exit(f"{command[0].name}: exit {done.returncode} at {stopper(command, fed)!r}")
    bad = unsettled = 0
    tally = {name: [0, 0, 0, 0] for name in groups}
    for (name, kind, text), rust, blood in zip(flat, *answers):
        rust, blood = settle(rust, text), settle(blood, text)
        if rust != blood and any(key in text for key in HASHED):
            if any(settle(ask_rust(kind, text), text) == blood for _ in range(40)):
                unsettled += 1
                rust = blood
        t = tally[name]
        t[0] += 1
        t[1] += rust.startswith("O|")
        t[2] += "!refused" in rust
        if rust != blood:
            t[3] += 1
            bad += 1
            if bad <= 10:
                at = next((i for i, (a, b) in enumerate(zip(rust, blood)) if a != b), min(len(rust), len(blood)))
                print(f"\n{name}: {text!r}\n  rust  {rust[max(0, at - 80):at + 160]}\n  blood {blood[max(0, at - 80):at + 160]}")
    for name, (total, parsed, refused, differ) in tally.items():
        print(f"{name}: {total} cases, {parsed} parsed, {refused} with a refused negotiation, {differ} differ")
    if unsettled:
        print(f"{unsettled} cases where Rust itself answers differently from run to run, and Blood gives one of its answers")
    sys.exit(bad > 0)


main()
