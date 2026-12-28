#!/usr/bin/env python3
"""Gives the Rust audio modules and the Blood ones the same scripts and compares every answer.

usage: run.py [--seed N] [--rounds N]

Needs libopus, alsa-lib, cargo and blood. The packets come from libopus's own encoder. `pw-dump` and
`pw-cat` are stand-ins that this program writes, so it never plays anything.
"""
import argparse
import ctypes
import json
import math
import os
import random
import re
import shutil
import subprocess
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
out = here / "out"
programs = {"rust": [here / "target/release/platform-linux-audio-parity"], "blood": [out / "parity", "audio"]}

ALSA_CONFIG = """
pcm.opennow_test_output { type null hint { show on description "OpenNOW isolated\\ntest output" } }
pcm.opennow_test_input { type null hint { show on description "OpenNOW test input|IOIDInput" } }
pcm.opennow_test_unnamed { type null hint { show on } }
pcm.opennow_test_accented { type null hint { show on description "Lautsprecher – Küche 🔊" } }
pcm.opennow_test_long { type null hint { show on description "%s" } }
pcm.opennow_test_failing_output { type file slave.pcm "null" file "/dev/full" format "raw" hint { show on description "Full" } }
pcm.opennow_test_recording { type file slave.pcm "null" file "%s" format "raw" hint { show on description "Recording" } }
pcm.default { type null }
pcm.null { type null }
"""
PIPEWIRE_ONLY, ALSA_ONLY = 2, 3


def words(*values):
    return " ".join(value.hex() if isinstance(value, bytes) else value.encode().hex() if isinstance(value, str)
                    else str(int(value)) for value in values)


def config(output="", alsa="default", rate=48000, channels=2, depth=12, preference=0, muted=0):
    return words(output, alsa, rate, channels, depth, preference, muted)


class Encoder:
    def __init__(self, rate, channels, application, bitrate, fec):
        self.lib = ctypes.CDLL("libopus.so.0")
        self.lib.opus_encoder_create.restype = ctypes.c_void_p
        status = ctypes.c_int()
        self.handle = ctypes.c_void_p(self.lib.opus_encoder_create(rate, channels, application, ctypes.byref(status)))
        assert status.value == 0
        for request, value in ((4002, bitrate), (4012, fec), (4014, 20 if fec else 0)):
            assert self.lib.opus_encoder_ctl(self.handle, request, ctypes.c_int(value)) == 0
        self.rate, self.channels, self.at = rate, channels, 0

    def frame(self, samples, frequency):
        pcm = (ctypes.c_float * (samples * self.channels))()
        for index in range(samples):
            level = 0.3 * math.sin(2 * math.pi * frequency * (self.at + index) / self.rate)
            for channel in range(self.channels):
                pcm[index * self.channels + channel] = level * (1 - 0.4 * channel)
        self.at += samples
        packet = ctypes.create_string_buffer(1275)
        size = self.lib.opus_encode_float(self.handle, pcm, samples, packet, 1275)
        assert size > 0, size
        return packet.raw[:size]


def opus_script(rng, rounds):
    lines = []
    for _ in range(rounds):
        decoder_rate = rng.choice([8000, 12000, 16000, 24000, 48000, 48000, 48000])
        clock = rng.choice([48000, 48000, 48000, 90000, 8000, 1])
        channels = rng.choice([1, 2, 2])
        lines.append(f"decoder {config(rate=decoder_rate, channels=channels)}")
        encoder = Encoder(rng.choice([24000, 48000]), rng.choice([1, 2]), rng.choice([2048, 2049, 2051]),
                          rng.choice([16000, 64000, 256000]), rng.random() < 0.3)
        timestamp, ssrc = rng.choice([0, 960, 2 ** 32 - 3000, rng.randrange(2 ** 32)]), rng.randrange(4)
        for _ in range(40):
            tenths = rng.choice([25, 50, 100, 200, 200, 200, 400, 600])
            data = encoder.frame(encoder.rate * tenths // 10000, rng.choice([220, 440, 1000]))
            roll = rng.random()
            if roll < 0.06:
                data = bytes(rng.randrange(256) for _ in range(rng.choice([1, 2, 5, 40, 400, 1275])))
            elif roll < 0.10:
                data = data[:rng.randint(1, len(data))]
            elif roll < 0.12:
                data = b"\xff" * 40
            elif roll < 0.18:
                changed = bytearray(data)
                changed[rng.randrange(len(changed))] ^= 1 << rng.randrange(8)
                data = bytes(changed)
            if rng.random() < 0.04:
                ssrc = rng.randrange(4)
            span = clock * tenths // 10000
            timestamp += span * rng.choice([1] * 12 + [2, 3, 7, 40, -1, 0]) + rng.choice([0] * 9 + [1, -1, 77, 2 ** 31])
            timestamp %= 2 ** 32
            packet = words(timestamp, clock, ssrc, data)
            lines.append(f"conceal {packet}")
            lines.append(f"{'dropped' if rng.random() < 0.08 else 'decode'} {packet}")
    return lines


def value(rng, depth=0):
    if depth > 2 or rng.random() < 0.7:
        return rng.choice([None, True, False, 0, 1, 80, 80.0, 1.5, -3, 2 ** 64 - 1, 2 ** 64, "", "Output", "no", "42", "+42", "auto", "é🔊"])
    if rng.random() < 0.5:
        return [value(rng, depth + 1) for _ in range(rng.randrange(4))]
    return {rng.choice(["info", "props", "id", "devices", "params"]): value(rng, depth + 1) for _ in range(3)}


def node(rng):
    names = ["alsa_output.usb", "alsa_output.usb", "hdmi", "bluez_output.1", "42", "+42", "-1", "007", "0", "auto", "", "18446744073709551616",
             "a\0b", "naïve", "x" * 1015, "x" * 1016, "é" * 507, "é" * 508]
    labels = ["Speakers", "HDMI / DisplayPort", "", "Küche 🔊", "🔊" * 1025, "a\nb", "\u0000"]
    props = {"media.class": rng.choice(["Audio/Sink"] * 6 + ["Audio/Source", "audio/sink"]), "node.name": rng.choice(names),
             "node.description": rng.choice(labels), "node.nick": rng.choice(labels),
             "device.id": rng.choice([80, 80, 81, 80.0, "80", -80]), "card.profile.device": rng.choice([0, 1, 2, 3])}
    for key in list(props):
        roll = rng.random()
        if roll < 0.12:
            del props[key]
        elif roll < 0.18:
            props[key] = value(rng)
    return {"id": rng.randrange(100), "type": rng.choice(["PipeWire:Interface:Node"] * 9 + ["PipeWire:Interface:Port"]), "info": {"props": props}}


def card(rng):
    route = lambda: {"direction": rng.choice(["Output", "Output", "Input"]), "available": rng.choice(["no", "no", "yes", "unknown"]),
                     "devices": rng.choice([[0], [1], [2, 3], [], [1.0], None, ["1"], 1])}
    params = {key: rng.choice([[route() for _ in range(rng.randrange(5))]] * 5 + [value(rng)])
              for key in ("EnumRoute", "Route") if rng.random() < 0.7}
    return {"id": rng.choice([80, 80, 81, 80.0]), "type": "PipeWire:Interface:Device", "info": rng.choice([{"params": params}] * 9 + [{}, None])}


def has_lone_surrogate(text):
    """serde_json refuses these and `protocol.parse_value` accepts them, so the comparison leaves them out."""
    return re.search(rb"\\u[dD][89a-fA-F]", re.sub(rb"\\u[dD][89abAB]..\\u[dD][c-fC-F]..", b"", text)) is not None


def dump(rng):
    while has_lone_surrogate(text := any_dump(rng)):
        pass
    return text


def any_dump(rng):
    objects = [rng.choice([node, node, card])(rng) for _ in range(rng.randrange(8))]
    if rng.random() < 0.2:
        objects.append(value(rng))
    text = json.dumps(value(rng) if rng.random() < 0.05 else objects, ensure_ascii=rng.random() < 0.5, indent=rng.choice([None, 2])).encode()
    roll = rng.random()
    if roll < 0.1:
        text = text[:rng.randrange(len(text) + 1)]
    elif roll < 0.3:
        changed = bytearray(text)
        changed[rng.randrange(len(changed))] = rng.choice(b'"\\{}[],:0e-.x\x00\x1f\xff\xc3 ')
        text = bytes(changed)
    return text


def device_words(rng):
    found = [(rng.choice(["alsa:a", "alsa:b", "alsa:c", "pipewire:hdmi"]), rng.choice(["A", "B"])) for _ in range(rng.randrange(5))]
    return " ".join([str(len(found))] + [words(*device) for device in found])


def device_script(rng, rounds):
    many = json.dumps([{"type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Audio/Sink", "node.name": f"s{n}"}}} for n in range(1025)])
    fixed = [b"", b"[]", b"{}", b"null", b"[", b"[]x", b"[1,]", b"[" * 127 + b"]" * 127, b"[" * 128 + b"]" * 128, b"\xef\xbb\xbf[]",
             b"[1e999]", b"[01]", many.encode()]
    lines = [f"sinks {words(text)}" for text in fixed]
    for _ in range(rounds * 20):
        lines.append(f"sinks {words(dump(rng))}")
        lines.append(f"listed {words(dump(rng))} " + ("0" if rng.random() < 0.3 else f"1 {device_words(rng)}"))
        lines.append(f"require {words(rng.choice(['alsa:a', 'alsa:b', 'missing']))} {device_words(rng)}")
    return lines


def settings_script(rng):
    lines = []
    names = ["", "pipewire:", "alsa:", "pipewire:x", "alsa:hw:0", "Alsa:x", "x", "alsa:a\0b", "alsa:" + "x" * 1019, "alsa:" + "x" * 1020,
             "pipewire:" + "é" * 507, "pipewire:" + "é" * 508, "pipewire:alsa:"]
    devices = ["default", "", " ", "\t\n", "\u00a0", "\u2003", "\u200b", "\u0085", " hw "]
    for name in names:
        for device in devices:
            lines.append(f"config {config(name, device)}")
    for rate in (0, 8000, 12000, 16000, 24000, 44100, 48000, 96000, 2 ** 32 - 1):
        for channels in (0, 1, 2, 3, 255):
            for depth in (0, 1, 256, 257, 2 ** 63):
                lines.append(f"config {config(rate=rate, channels=channels, depth=depth)}")
                lines.append(f"decoder {config(rate=rate, channels=channels, depth=depth)}")
    for size in (0, 1, 1274, 1275, 1276, 5000):
        for clock in (0, 1, 48000):
            lines.append(f"packet {words(rng.randrange(2 ** 32), clock, 7, bytes(size))}")
    for lead in (0, 40, 41, 1920, 3840):
        for queued in (0, 1, 9, 10, 11, 479, 480, 481, 959, 960, 961, 4000):
            for channels in (1, 2):
                lines.append(f"lead {lead} {queued} {channels}")
    commands = [["true"], ["false"], ["printf", "abc"], ["sh", "-c", "exit 3"], ["sh", "-c", "kill -9 $$"], ["sh", "-c", "kill -6 $$"], ["sh", "-c", "kill -34 $$"],
                ["sleep", "5"], ["sh", "-c", "exec >&-; sleep 5"], ["sh", "-c", "cat; echo x"], ["head", "-c", "4194304", "/dev/zero"], ["head", "-c", "4194305", "/dev/zero"],
                ["opennow-no-such-program"], ["/etc/passwd"], ["/"], ["./missing"], [""]]
    for command in commands:
        slow = "sleep 5" in " ".join(command)
        lines.append(f"query {150 if slow else 3000} {words(command[0], len(command) - 1, *command[1:])}")
    return lines


def outputs():
    """Scripts that open an output, each with what is unusual about its machine."""
    plays = []
    for name in ("opennow_test_output", "opennow_test_missing", "opennow_test_recording", "a\0b"):
        for rate, channels in ((48000, 2), (8000, 1)):
            plays.append(f"play {config(alsa=name, rate=rate, channels=channels, preference=ALSA_ONLY)} 5000")
    for name in ("opennow_test_output", "opennow_test_missing", "opennow_test_accented", "opennow_test_input"):
        plays.append(f"play {config('alsa:' + name)} 960")
    alsa = ["alsa", "probe 1"] + plays + [f"play {config(alsa='opennow_test_failing_output', preference=ALSA_ONLY)} 96000"]
    pipewire = ["all", "probe 0"] + [f"play {config(output, preference=preference, rate=rate, channels=channels, alsa=alsa)} {1920 if rate == 48000 else 480}" for output, preference, rate, channels, alsa in (
        ("", 0, 48000, 2, "opennow_test_output"), ("", 1, 48000, 2, "opennow_test_missing"), ("", PIPEWIRE_ONLY, 8000, 1, "default"),
        ("pipewire:opennow sink", 0, 48000, 2, "default"), ("pipewire:unplugged", 0, 48000, 2, "default"), ("pipewire:missing", 0, 48000, 2, "default"),
        ("", 0, 48000, 2, "opennow_test_missing"))]
    pipewire += [f"fallback {backend} {config(output, preference=preference, alsa='opennow_test_output')}"
                 for backend in (0, 1) for preference in range(4) for output in ("", "alsa:opennow_test_output")]
    return {
        "alsa": (alsa, {}), "alsa muted": ([f"play {config(alsa='opennow_test_recording', preference=ALSA_ONLY, muted=1)} 5000"], {}),
        "alsa mono": ([f"play {config(alsa='opennow_test_recording', preference=ALSA_ONLY, channels=1)} 5000"], {}),
        "alsa stereo": ([f"play {config(alsa='opennow_test_recording', preference=ALSA_ONLY)} 5000"], {}),
        "pipewire": (pipewire, {}), "pipewire with --raw": (pipewire, {"PARITY_HELP": "--raw"}),
        "pw-cat exits": (pipewire, {"PARITY_CAT": "exit 3"}), "pw-cat killed": (pipewire, {"PARITY_CAT": "kill -9 $$"}),
        "pw-cat help fails": (pipewire, {"PARITY_HELP_STATUS": "1"}), "pw-dump fails": (pipewire, {"PARITY_DUMP_STATUS": "4"}),
        "pw-dump malformed": (pipewire, {"PARITY_DUMP": "[{]"}), "pw-dump empty": (pipewire, {"PARITY_DUMP": "[]"}),
        "no PipeWire socket": (pipewire, {"XDG_RUNTIME_DIR": "/nonexistent"}), "no runtime directory": (pipewire, {"XDG_RUNTIME_DIR": None}),
        "no PipeWire programs": (pipewire, {"PATH": "/nonexistent"}), "no PATH": (pipewire[:3], {"PATH": None}),
    }


SINKS = [{"id": 80, "type": "PipeWire:Interface:Device", "info": {"params": {"EnumRoute": [{"direction": "Output", "available": "no", "devices": [3]}]}}}] + [
    {"id": 40 + at, "type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Audio/Sink", "node.name": name, "device.id": 80, "card.profile.device": at}}}
    for at, name in ((1, "opennow sink"), (3, "unplugged"))]


def machine(name):
    """A directory with one program's stand-ins, ALSA config and recordings, and the environment that uses them."""
    root = out / name
    shutil.rmtree(root, ignore_errors=True)
    (root / "bin").mkdir(parents=True)
    (root / "run").mkdir()
    (root / "run/pipewire-0").touch()
    (root / "asound.conf").write_text(ALSA_CONFIG % ("é" * 1100, root / "recording"))
    (root / "bin/pw-dump").write_text('#!/bin/sh\nprintf %s "$PARITY_DUMP"\nexit $PARITY_DUMP_STATUS\n')
    (root / "bin/pw-cat").write_text(f'''#!/bin/sh
if [ "$1" = --help ]; then echo "$PARITY_HELP"; exit $PARITY_HELP_STATUS; fi
for argument; do printf '%s\\n' "$argument" >>{root}/arguments; done
eval "$PARITY_CAT"
exec cat >/dev/null
''')
    for program in ("pw-dump", "pw-cat"):
        (root / "bin" / program).chmod(0o755)
    return root, {**os.environ, "ALSA_CONFIG_PATH": str(root / "asound.conf"), "XDG_RUNTIME_DIR": str(root / "run"), "PATH": f"{root}/bin:{os.environ['PATH']}",
                  "PARITY_HELP": "--playback", "PARITY_HELP_STATUS": "0", "PARITY_DUMP": json.dumps(SINKS), "PARITY_DUMP_STATUS": "0", "PARITY_CAT": ""}


def compare(title, lines, changes):
    answers, files = {}, {}
    for name, command in programs.items():
        root, environment = machine(name)
        environment = {key: text for key, text in {**environment, **changes}.items() if text is not None}
        run = subprocess.run(command, input="".join(line + "\n" for line in lines).encode(), capture_output=True, env=environment)
        if run.returncode != 0:
            sys.exit(f"{title}: {name} exited {run.returncode}: {run.stderr.decode()[-2000:]}")
        answers[name] = run.stdout.decode().split("\n")[:-1]
        files[name] = {file: (root / file).read_bytes() for file in ("arguments", "recording") if (root / file).exists()}
    # Blood's JSON decoder words its errors differently from serde_json's.
    rust, blood = ([re.sub(r"(Invalid pw-dump response: )[^;]*", r"\1..", answer) for answer in answers[name]] for name in ("rust", "blood"))
    if not len(rust) == len(blood) == len(lines):
        sys.exit(f"{title}: {len(lines)} operations, {len(rust)} Rust answers, {len(blood)} Blood answers")
    different = [(line, *pair) for line, *pair in zip(lines, rust, blood) if pair[0] != pair[1]]
    counts = {}
    for line, answer in zip(lines, rust):
        kind = counts.setdefault(line.split(" ")[0], [0, set(), 0])
        kind[0] += 1
        kind[1].add(answer)
        kind[2] += answer.startswith("error")
    summary = ", ".join(f"{name} {total} ({len(distinct)} distinct, {errors} errors)" for name, (total, distinct, errors) in counts.items())
    recorded = "".join(f", {file} {len(data)} bytes" for file, data in files["rust"].items())
    same_files = files["rust"] == files["blood"]
    print(f"{'FAIL' if different or not same_files else 'ok  '} {title}: {summary}{recorded}")
    for line, expected, actual in different[:12]:
        print(f"  {line[:300]}\n    rust  {expected[:300]}\n    blood {actual[:300]}")
    if not same_files:
        print(f"  files differ: rust {files['rust']!r:.600}\n  blood {files['blood']!r:.600}")
    return not different and same_files


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--rounds", type=int, default=100)
    options = parser.parse_args()
    out.mkdir(exist_ok=True)
    subprocess.run(["cargo", "build", "--release", "-q"], cwd=here, check=True)
    subprocess.run(["blood", "build", "platform_linux.parity.main", "-o", str(out / "parity")], cwd=here.parents[2], check=True)
    rng = random.Random(options.seed)
    scripts = {"settings": (settings_script(rng), {}), "devices": (device_script(rng, options.rounds), {}), "opus": (opus_script(rng, options.rounds), {}), **outputs()}
    sys.exit(0 if all([compare(title, lines, changes) for title, (lines, changes) in scripts.items()]) else 1)


main()
