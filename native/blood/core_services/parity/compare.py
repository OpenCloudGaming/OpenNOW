#!/usr/bin/env python3
"""Compares the Rust and Blood parity programs on generated and malformed inputs.

usage: compare.py RUST_PROGRAM BLOOD_PROGRAM [--seed N] [--cases N] [--only OPERATION]
"""
import argparse
import base64
import faulthandler
import hashlib
import json
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).parent))
import fake_discord
import fake_push

WORDS = ["token", "Token", "TOKEN", "to\u212aen", "pa\u017f\u017fword", "password", "secret", "Authorization",
         "authorization", "Bearer", "bearer", "GFNJWT", "gfnjwt", "basic", "http://", "https://", "HTTPS://x.y/z",
         "wss://", "/home/", "/HOME/alice/x", "/users/", "/Users/Bob", "C:\\Users\\Alice", "c:\\\\users\\\\bob\\\\v",
         "d:\\users\\", "user@example.com", "@", "access_token", "my_secret_key", "x_token_y", "stats", "HEVC",
         "caf\u00e9", "\U0001f3ae", "\u00e9token", "1token", "a", "abc.def", "outcome=ok", "\u2026"]
GLUE = [" ", "  ", "\t", "\n", "\r", "\u00a0", "\u2003", "\u3000", "\u0085", "\x00", "\x1b", "\u200b", "=", ":", " = ",
        ": ", "\"", "'", "\\", "\\\"", "\\'", ",", ";", "{", "}", "[", "(", ")", ".", "_", "-", "", "", ""]


def line(rng):
    return "".join(rng.choice(rng.choice((WORDS, GLUE))) for _ in range(rng.randint(0, 24)))


def timestamp(rng):
    year = rng.choice(["2026", "0000", "9999", "1969", "2024", "+2026", "-1", "+262142", "+262143", "-262143", "-262144",
                       "20260", "26", "", "+99999999999999999999", " 2026", "1900", "2000"])
    pair = lambda: rng.choice(["01", "1", "02", "12", "28", "29", "30", "31", "00", "13", "23", "24", "59", "60", "61",
                               " 5", "", "003", "\u00a02"])
    fraction = rng.choice(["", ".", ".1", ".123", ".000", ".999999999", ".1234567891234", ".x"])
    tail = rng.choice(["Z", "Z", "", "ZZ", "z", " ", "+00:00", "."])
    text = f"{year}-{pair()}-{pair()}{rng.choice('TTTTt ')}{pair()}:{pair()}:{pair()}{fraction}{tail}"
    if rng.random() < 0.3:
        text = rng.choice(["0", "-0", "+5", "-5", "+-5", "-+5", "--5", "+", "-", "", "00012", "1.5", "0x10", "\u0661",
                           "9223372036854775807", "9223372036854775808", "-9223372036854775808",
                           "-9223372036854775809", "1766683660000", "12Z", "1_000"])
    return text


def arbitrary(rng):
    points = [rng.choice((rng.randrange(0x80), rng.randrange(0x800), rng.randrange(0x3100), rng.randrange(0x110000)))
              for _ in range(rng.randint(0, 80))]
    return "".join(chr(point) for point in points if not 0xD800 <= point <= 0xDFFF)


FIELDS = {
    "endpoint-evidence": ["connectionInfo", "transportMode", "signalingUrl", "reportedNativeTransport", "usage",
                          "appLevelProtocol", "protocol", "port", "resourcePath", "ip"],
    "profile-evidence": ["negotiatedStreamProfile", "codec", "codecSource", "colorQuality", "enableHdr",
                         "requestedStreamingFeatures", "finalizedStreamingFeatures", "bitDepth", "chromaFormat"],
    "runtime-evidence": ["supportsVideoDecode", "supportsVideoPresent", "nativeHdrSupported", "protocolVersion",
                         "videoBackends", "graphicsAdapters", "backend", "platform", "available", "reason", "codecs",
                         "codec", "hdrSupported", "name", "active", "h265Main10"],
    "drop-evidence": ["embeddedStream", "lastSessionReport", "drops", "videoDropCount", "audioDiscardedMs",
                      "audioPacketDropCount", "callbackDropCount", "otherQueueDropCount"],
}
LISTS = {"connectionInfo", "videoBackends", "graphicsAdapters", "codecs"}
GROUPS = LISTS | {"negotiatedStreamProfile", "requestedStreamingFeatures", "finalizedStreamingFeatures",
                  "embeddedStream", "lastSessionReport", "drops"}
SCALARS = [None, True, False, 0, 1, 7, -1, -0.0, 1.5, 50.0, 1e100, 65535, 65536, 4294967295, 4294967296, 2**53 - 1, 2**53,
           2**63, 2**64 - 1, "", "0", "+7", "-7", "65536", " 1", "nvst", "webrtc", "NVST", "H264", "H265", "HEVC", "AV1",
           "request", "server", "unreported", "8bit_420", "10bit_444", "vulkan", "v4l2", "software", "d3d11", "linux",
           "cross-platform", "h264", "h265", "av1", "hevc"]
URLS = ["/relative", "rtsps://u:p@host:48322/x", "RTSP://h", "https://h:443/", "https://h:0", "http://[::1]:81/", "wss://",
        "wss://h/?token=a", "ws://h", "ftp://h", "rtsp:", "https:h", "wss:/h", "mailto:a", "h:80", " https://h", "https://a b",
        "https://\u00e9.example:8443", "http://h:65536", "http://h:", "file:///x", "unknown://h:5", "\\\\h\\x", "wss://1.2.3.999"]


def document(rng, fields, depth=0):
    out = {}
    for field in fields:
        chance = rng.random()
        if chance < 0.35:
            continue
        if field in GROUPS and chance > 0.45 and depth < 4:
            if field in LISTS:
                size = rng.choice([0, 1, 1, 2, 3, 5, 9, 17]) if depth == 0 else rng.choice([0, 1, 2, 5, 9])
                out[field] = [rng.choice(SCALARS) if rng.random() < 0.15 or field == "codecs" and rng.random() < 0.5
                              else document(rng, fields, depth + 1 + (size > 3)) for _ in range(size)]
            else:
                out[field] = document(rng, fields, depth + 1)
        elif field in ("signalingUrl", "resourcePath"):
            out[field] = rng.choice(URLS)
        elif field in ("reason", "name"):
            out[field] = line(rng)
        else:
            out[field] = rng.choice(SCALARS)
    return out


LOGS = ["previous.log", "current.log", "qt-native.log.previous", "qt-native.log", "native-streamer.log.previous",
        "native-streamer.previous.log", "native-streamer.log", "core-process.log.previous", "core-process.log"]


def log_bytes(rng):
    out = b""
    for _ in range(rng.choice([0, 1, 1, 2, 5, 90])):
        stamp = rng.choice(["", "", timestamp(rng), str(rng.randint(-5, 60)), str(rng.randint(-5, 60)),
                            f"1970-01-01T00:00:00.{rng.randint(0, 99):03}Z"])
        out += (stamp + rng.choice([" ", " ", ""]) + line(rng)).encode()
        out += rng.choice([b"\n", b"\n", b"\n", b"\r\n", b"", b"\xff\n", b"\xe2\x82\n", b"\xf0\x9f\x8e \xc0\xaf\n"])
    return out


def log_files(rng, number):
    steps = []
    for _ in range(rng.randint(2, 14)):
        action = rng.choice(["write", "write", "append", "append", "append", "rename", "restart", "record", "refresh",
                             "refresh", "refresh", "snapshot", "export", "acceptance"])
        step = {"do": action, "name": rng.choice(LOGS)}
        if action in ("write", "append"):
            step["hex"] = log_bytes(rng).hex()
        elif action == "rename":
            step["to"] = rng.choice(LOGS + ["master.log"])
        elif action == "record":
            # The time of a recorded entry differs between the programs, so it goes to a log that is then removed.
            step.update(name=line(rng), event=line(rng), detail=line(rng) * rng.choice([1, 1, 40, 900]))
            empty = {"do": "write", "name": "current.log", "hex": ""}
            steps += [empty, step, {"do": "restart"}, empty]
            continue
        elif action in ("export", "acceptance"):
            runtime = document(rng, rng.choice(list(FIELDS.values())))
            if action == "acceptance":
                runtime.update(schemaVersion=rng.choice([1, 1, 1, 2, "1", 1.0]), kind="opennow.live-acceptance")
                runtime.pop("signalingUrl", None)
            else:
                runtime[rng.choice(["accessToken", "Password_1", "note"])] = [line(rng), {line(rng): line(rng)}]
            step["runtime"] = runtime
        steps.append(step)
    return {"root": f"case-{number}", "steps": steps}


def large_logs():
    """Files at the rotation, merge and tail limits."""
    rotation, merge, tail = 5 * 1024 * 1024, 16 * 1024 * 1024, 262_144
    number = 0
    for limit, name in ((rotation, "current.log"), (merge, "qt-native.log"), (tail, "core-process.log")):
        for size in (limit - 1, limit, limit + 1, limit + 20):
            for end in (b"", b"\n", b"\n12 last\n", b"\n12 a\n" + b"x" * 19 + b"\n"):
                number += 1
                yield {"root": f"large-{number}", "steps": [
                    {"do": "write", "name": name, "hex": b"11 first\n".hex()},
                    {"do": "size", "name": name, "size": size - len(end)},
                    {"do": "append", "name": name, "hex": end.hex()},
                    {"do": "restart"}, {"do": "snapshot"}, {"do": "refresh"},
                    {"do": "append", "name": name, "hex": b"13 more\n".hex()}, {"do": "refresh"}]}


EVENTS = ["app_opened", "signed_in", "game_launch_requested", "session_started", "session_ended", "session_error",
          "frame_drops_detected", "library_load_failed", "bug_report_sent", "consent_changed", "purchase", ""]
PROPS = {
    "gpu_vendor": "id", "package_kind": ["msi", "dmg", "rpm"], "provider_code": "id", "alliance_partner": "bool",
    "membership_tier": "id", "restored": "bool", "game_id": "id", "game_title": "text", "store": "text", "zone": "id",
    "codec": ["h264", "h265", "av1", "hevc"], "resolution": "size", "fps_target": "number", "hdr": "bool",
    "decoder_backend": "id", "first_frame_ms": "number", "queue_wait_s": "number", "duration_s": "number",
    "outcome": ["clean", "user_stopped", "remote_ended", "error", "Clean"], "error_code": "id", "recoveries": "number",
    "video_drop_count": "number", "avg_fps": "number", "avg_ping_ms": "number", "avg_packet_loss_pct": "number",
    "decoder_errors": "number", "stage": ["create", "poll", "claim", "prepare", "start", "stream", "presentation", "x"],
    "code": "id", "dropped": "number", "window_s": "number", "report_id": "id", "issue_id": "id",
    "kind": ["session_error", "stream_error", "frame_drops", "library_error", "manual", "auto"], "automatic": "bool",
    "value": ["enabled", "disabled", "unset"], "source": ["signin_notice", "first_run_sheet", "settings", "web"],
}


def analytics(rng):
    def prop(kind):
        if rng.random() < 0.1:
            return rng.choice(SCALARS + [[], {}])
        if isinstance(kind, list):
            return rng.choice(kind)
        if kind == "bool":
            return rng.random() < 0.5
        if kind == "text":
            return rng.choice((line, arbitrary))(rng) * rng.choice([1, 1, 3])
        if kind == "size":
            return rng.choice(["1920x1080", "0x0", "x1", "1x", "1x2x3", "99999x99999", "100000x1", "1X2", "1 x2", "", "\u0661x1"])
        if kind == "number":
            return rng.choice([0, -0.0, -1, 0.004, 0.005, 1.005, 2.675, 99.995, 100, 100.0, 100.001, 1000, 1000.001, 3600,
                               86400, 604800.004, 1e5, 1e12, 1e12 + 1, 1e300, rng.random() * 10 ** rng.randint(-3, 13)])
        return rng.choice(["d3d11", "GFN-PC:1.2_x", "a b", "", "x" * 64, "x" * 65, "\u00e9", "E42", line(rng)])
    props = {key: prop(kind) for key, kind in PROPS.items() if rng.random() < 0.8}
    request = {"event": rng.choice(EVENTS), "props": rng.choice([props] * 9 + [None]),
               "gpu": rng.choice([None, "NVIDIA RTX", "gtx", "ATI x", "ati", "Arc A770", "arc", "Adreno", "APPLE M1", "\u212airis", line(rng)]),
               "capabilities": document(rng, FIELDS["runtime-evidence"])}
    if rng.random() < 0.7:
        request["uiSurface"] = rng.choice(["desktop", "console", "web", "", None, 1])
    accounts = [None, {"userId": "a", "providerIdpId": "b"}, {"providerIdpId": "b", "userId": "a"}, {"userId": "c"}]
    request["queue"] = [item for _ in range(rng.choice([0, 0, 1, 2, 4])) for item in
                        [{"install": rng.choice(["i", "j"]), "account": rng.choice(accounts),
                          "props": rng.choice([{}, {"os": 1, "z": 2, "app_version": None}])}] * rng.choice([1, 2, 99, 100, 101])]
    return request


METHODS = ["session.create", "session.poll", "session.claim", "streamer.prepare", "streamer.start", "catalog.library.list",
           "settings.set", ""]
CODES = ["session_error", "cancelled", "busy", "Bad Code", "\u00e9", "", "x" * 70, "network_error", "update_pending", "E-1"]


def reports(rng, number):
    metrics = {key: rng.choice([0, 1, -1, 60, 1.5, 1e6, 1000001, "1", None]) for key in
               ("droppedFrames", "windowSeconds", "framesPerSecond", "packetLossPercent", "pingMs", "decodeTimeMs", "other")
               if rng.random() < 0.6}
    incident = {"kind": rng.choice(["stream_error", "frame_drops", "frame_drops", "library_error", None]),
                "code": rng.choice(CODES + ["a_1"] * 6), "message": line(rng), "metrics": rng.choice([metrics, metrics, None])}
    now, week = 10**12, 7 * 24 * 60 * 60 * 1000
    names = [rng.choice([f"{now - rng.choice([0, 5, week - 1, week, week + 1, 2 * week, -5]):013}-{rng.randrange(9)}",
                         f"{rng.randrange(9)}", "junk", "+999999999999-a", "", "-1", f"{now}"]) for _ in range(rng.randint(0, 9))]
    files = [{"name": name + suffix, "text": rng.choice(["{}", "{}", "{}", "", "[", "null"])} for name in names
             for suffix in (".json", ".log.gz", ".json.tmp", ".txt") if rng.random() < 0.5]
    launches = [{"title": rng.choice(["Portal", None, line(rng), arbitrary(rng) * 3]), "appId": rng.choice(["1", "2", "3", "4", "5", "6", None, line(rng)])}
                for _ in range(rng.randint(0, 9))]
    return {"root": f"reports-{number}", "settings": rng.choice([{"automaticBugReports": rng.choice(["enabled", "disabled", "unset", "", None, 1])}, {}]),
            "launches": launches, "method": rng.choice(METHODS), "code": rng.choice(CODES), "message": line(rng), "incident": incident,
            "title": rng.choice([None, 1, "", " a ", " ab ", "\u00e9" * 9, "\u00e9" * 10, line(rng)]), "files": files,
            "install": rng.choice(["0" * 32, "0" * 31, "aB" * 16, "g" * 32, ""]), "account": rng.choice(SCALARS + [{}, {"b": 1, "a": None}, []])}


NAMES = ["zone-a", "player", "p@ss/word", "a b:c", "\u00e9\U0001f3ae", "%41", "[x]^|~`{}", "", "'\"<>\\", "\t\x7f"]


def thanks(rng):
    host = "altaria.proxy.rlwy.net:51545"
    url = rng.choice([f"http://a:b@{host}", f"http://a:b@{host}/", f"http://a:@{host}", f"http://:b@{host}", f"http://a:b@{host}/x", f"https://a:b@{host}",
                      f"http://a:b@{host}/?", f"http://a:b@{host}/#", f"HTTP://a b:c\u00e9%zz@ALTARIA.proxy.rlwy.net:51545", "http://a:b@altaria.proxy.rlwy.net", "", "x",
                      f" http://a:b@{host} ", f"http://a:b:c@{host}/."])
    zone = lambda: rng.choice([None, 1, [], "x"]) if rng.random() < 0.1 else {
        key: rng.choice(SCALARS) for key in ("QueuePosition", "Last Updated", "Region", "eta", "title", "region", "is4080Server", "is5080Server", "nuked", "other")
        if rng.random() < 0.8}
    payload = {"status": rng.choice([True] * 9 + [False, 1, None]), "data": rng.choice([{name: zone() for name in rng.sample(NAMES, rng.randint(0, 6))}] * 9 + [None, []])}
    link = lambda: rng.choice(["/player", "//github.com/x", "https://github.com/a?b=1&amp;c=2", "https://AVATARS.githubusercontent.com/u/2", "https://evil.example/", "http://github.com/x",
                               "javascript:x", " /a b ", "", "https://github.com:443/x", "https://user-images.githubusercontent.com/\u00e9", "https://github.com.evil/x", "/a&quot;b"])
    label = lambda: rng.choice(["@player", "@@ x ", "a&amp;lt;b", "", "Private Sponsor", "\u00e9", "@", "a&#39;b"])
    piece = lambda: rng.choice([f'<a class="x" href="{link()}">', f'<A HREF="{link()}">', f'<img alt="{label()}" src="{link()}">', f'<img\n aria-label="{label()}" x src="{link()}">',
                                f'<img src="{link()}" alt="{label()}">', "</a>", "private \u017fponsor", "PRIVATE SPONSOR", "text", "</DIV>", "<div>", "\n"])
    html = "".join(rng.choice(['<div class="d-flex mb-1 mr-1">', '<DIV class="d-flex mb-1 mr-1" id=1>', '<div class="d-flex">']) + "".join(piece() for _ in range(rng.randint(0, 4)))
                   + rng.choice(["</div>", "</div>", "</div>", ""]) for _ in range(rng.choice([0, 1, 2, 5, 120])))
    people = [{key: rng.choice(values) for key, values in {
        "login": ["a", " b ", "x[bot]", "GitHub-Copilot", "", None, 1, "claudette", "\u00e9"], "avatar_url": [link(), "https://github.com/a.png", "https://github.com/a.png", None],
        "html_url": ["https://github.com/a", "https://github.com/a", link()], "contributions": [0, 5, -1, 1.0, None, 2**64 - 1], "type": ["User", "User", "Bot", None, 2]}.items() if rng.random() < 0.9}
        for _ in range(rng.randint(0, 4))]
    return {"payload": payload, "user": rng.choice(NAMES), "password": rng.choice(NAMES), "url": url, "html": html, "people": people}


HOSTS = ["127.0.0.1", "[::1]", "[::ffff:10.0.0.1]", "[::ffff:8.8.8.8]", "[2001:db8::1]", "[2606:4700::1]", "[fe80::1]", "[febf::1]", "[fec0::1]", "[fdff::1]", "[ff02::1]",
         "[::]", "[::2]", "2130706433", "0x7f.1", "8.8.8.8", "8.8.8.8.", "100.63.0.1", "100.64.0.1", "100.127.0.1", "100.128.0.1", "172.15.0.1", "172.16.0.1", "172.31.0.1",
         "172.32.0.1", "192.0.2.1", "192.0.3.1", "192.168.0.1", "198.17.0.1", "198.18.0.1", "198.19.0.1", "198.51.100.1", "203.0.113.1", "169.254.1.1", "169.253.1.1",
         "223.0.0.1", "224.0.0.1", "239.0.0.1", "240.0.0.1", "255.255.255.255", "255.255.255.254", "0.0.0.0", "10.1.1.1", "localhost", "LOCALHOST.", "a.localhost", "x.local",
         "x.local..", "local", "img.nvidiagrid.net", "\u00e9.example", "a b", ""]


def artwork(rng, number):
    good = ["https://img.nvidiagrid.net/a.jpg", "https://cdn.example/b?x=1#y", "http://8.8.8.8/\u00e9"]
    urls = [rng.choice(good + [f"{rng.choice(['http', 'https', 'ftp', 'HTTP'])}://{rng.choice(HOSTS)}{rng.choice(['', '/', '/x y', ':80/x'])}"] * 6
                       + ["https://u:p@cdn.example/x", "https://u@cdn.example/x", " https://cdn.example/b ", "https://cdn.example/" + "x" * rng.choice([4076, 4077]), "../x", "", "\u00a0"])
            for _ in range(8)] + good
    key = lambda: hashlib.sha256(rng.choice(good).encode()).hexdigest() if rng.random() < 0.8 else rng.choice(["a" * 64, "F" * 64, "g" * 64, "a" * 63])
    ends = [".jpg", ".png", ".webp", ".gif", ".avif", ".JPG", ".part", "", ".jpg.png"]
    names = {f"objects/{key()}{rng.choice(ends[:5] + ends)}" for _ in range(rng.randint(0, 5))}
    seen, files = set(), []
    for name in sorted(names):
        # Which of two files for one key wins depends on the directory order.
        if name[:72] not in seen:
            seen.add(name[:72])
            files.append({"name": name, "text": "x" * rng.randint(0, 40)})
    entries = {rng.choice(files)["name"][8:72] if files else key(): {"extension": "jpg", "sizeBytes": 1, "lastAccessMs": rng.choice([5, 2**52, 2**52, 2**52])} for _ in range(2)}
    index = {"version": rng.choice([1, 1, 1, 2]), "entries": entries}
    if rng.random() < 0.1:
        next(iter(entries.values())).update(rng.choice([{"extension": 1}, {"sizeBytes": -1}, {"lastAccessMs": 1.5}]))
    for name in ("index.json", "index.json.backup"):
        if rng.random() < 0.6:
            files.append({"name": name, "text": rng.choice([json.dumps(index)] * 4 + ["", "{}", "["])})
    return {"root": f"artwork-{number}", "files": files, "urls": urls}


def media(rng, number):
    stems = ["shot", "OpenNOW-game-1", "OpenNOW-game-1-thumb", "a b%#", "\u00e9", ".hidden", "x.y", "", "Game-Two", "q^" if os.name == "nt" else "q?^"]
    ends = [".png", ".PNG", ".jpg", ".webp", ".mkv", ".mp4", ".MKV", ".txt", "", ".", "-thumb.jpg", ".mkv.part"]
    name = lambda: (rng.choice(stems) + rng.choice(ends)) or "x"
    files = sorted({f"{rng.choice(['Screenshots', 'Recordings'])}/{name()}" for _ in range(rng.randint(0, 9))} - {"Screenshots/.", "Recordings/."})
    paths = ["ROOT/" + rng.choice(["Recordings/", "Recordings/../Recordings/", "Screenshots/", "", "./Recordings//", "missing/", "missing/deep/"])
             + rng.choice(["OpenNOW-new.mkv", "OpenNOW-game-1.mkv", "OpenNOW-a..b.mkv", "new.mkv", "OpenNOW-new.mp4", "OpenNOW-new.mkv/", "OpenNOW-", "OpenNOW-.mkv", ""]) for _ in range(3)]
    ids = [rng.choice([file.split("/")[1] for file in files] * 2 + ["", "..", ".", "a/b", "/x", "x/", "missing.png", None, 1]) for _ in range(6)]
    return {"root": f"media-{number}", "files": files, "paths": paths + rng.choice([[], ["OpenNOW-x.mkv"], [""], ["/OpenNOW-x.mkv"]]), "ids": ids,
            "titles": ["", rng.choice(["Game Two", "--", "OPENNOW", "x\u00e9y", line(rng)])]}


def pin_record(rng, pin):
    log_n, r, p, size = rng.choice([(1, 1, 1, 32), (4, 8, 1, 32), (4, 1, 2, 64), (3, 2, 1, 10), (4, 8, 1, 9)])
    salt = rng.randbytes(rng.choice([0, 8, 16]))
    key = hashlib.scrypt(pin.encode(), salt=salt, n=2**log_n, r=r, p=p, dklen=size)
    record = {"version": 1, "algorithm": "scrypt", "logN": log_n, "r": r, "p": p, "keyLength": size,
              "salt": base64.b64encode(salt).decode(), "hash": base64.b64encode(key).decode()}
    if rng.random() < 0.25:
        field = rng.choice(list(record))
        record[field] = {"version": 2, "algorithm": "argon", "logN": rng.choice([64, 255, 256]), "r": 0, "p": 0, "keyLength": 33,
                         "salt": rng.choice([record["salt"].rstrip("="), "????", "AB=="]), "hash": record["hash"] + "="}[field]
    return record


USERS = ["user", "b", "", "\u00e9\n\"", "User"]


def profiles(rng, number):
    """Steps on a saved file."""
    stored = []
    for user in rng.choices(USERS, k=rng.randint(0, 4)):
        attempts = {"failedAttempts": rng.choice([0, 1, 3, 4, 4, 5, 9]), "lockoutLevel": rng.choice([0, 1, 3, 4, 99]),
                    "lockedUntilMs": rng.choice([None, None, None, 0, 1, 2**62, 2**64 - 1])}
        profile = {"userId": user, "pin": rng.choice([None, pin_record(rng, "1234"), pin_record(rng, "1234")]),
                   "attempts": attempts, "updatedAtMs": rng.randint(0, 9)}
        if rng.random() < 0.06:
            owner = rng.choice([profile, attempts])
            field = rng.choice(list(owner))
            owner.update({field: rng.choice([-1, 2**32, 1.0, "1", [], None])}) if rng.random() < 0.6 else owner.pop(field)
        stored.append(profile)
    file = json.dumps({"version": rng.choice([1, 1, 1, 7]), "profiles": stored, **({"other": 1} if rng.random() < 0.2 else {})})
    if rng.random() < 0.05:
        file = rng.choice(["", "{}", "[]", file[:-1], '{"version":1}', '{"version":null,"profiles":[]}'])
    steps = []
    for _ in range(rng.randint(1, 9)):
        action = rng.choice(["verify", "verify", "verify", "verify", "status", "status", "clear", "set", "forget", "forget-all"])
        if action == "forget-all" and rng.random() < 0.7:
            continue
        pin = rng.choice(["1234", "1234", "0000", "0000", "0000", "12345", "", "\uff11234", "12a4"])
        step = {"do": action, "user": rng.choice(USERS), "pin": pin}
        if action == "set":
            step.update(pin=rng.choice(["4321x", "", "4321", "4321"]), current=rng.choice([None, "0000", "123", "1234"]))
        steps.append(step)
        steps.append({"do": "status", "user": step["user"]})
    return {"root": f"profiles-{number}", "file": file, "steps": steps}


WORK = Path(tempfile.gettempdir()) / f"core-services-parity-{os.getpid()}"


def run(program, requests):
    """Both programs work in a directory of the same name, since answers contain paths."""
    data = "".join(f"{operation} {text.encode().hex()}\n" for operation, text in requests).encode()
    work = WORK / str(threading.get_ident())
    work.mkdir(parents=True)
    try:
        done = subprocess.run([program], input=data, capture_output=True, cwd=work, timeout=300)
    except subprocess.TimeoutExpired as error:
        raise RuntimeError(f"{program} did not finish: {(error.stderr or b'').decode()[-2000:]}") from None
    finally:
        shutil.rmtree(work)
    if done.returncode != 0:
        raise RuntimeError(f"{program} exited {done.returncode}: {done.stderr.decode()[:2000]}")
    return [bytes.fromhex(line).decode() for line in done.stdout.decode().split("\n")[:-1]]


def settled(request, answer):
    """The answer without new salts, hashes and times, which `cross_checks` covers."""
    def new(match):
        return match[0] if json.dumps(match[2]) in request else match[1] + "new"
    answer = re.sub(r'("(?:salt|hash)": )"([^"]*)"', new, answer)
    return re.sub(r'("(?:updatedAtMs|lockedUntilMs)": )\d{13}\b', r"\1now", answer)


def cross_checks(rust, blood):
    """Each program opens a PIN file the other wrote."""
    for writer, reader in ((rust, blood), (blood, rust)):
        steps = [{"do": "set", "user": "user", "pin": "4321"}, {"do": "verify", "user": "user", "pin": "0000"}]
        written = run(writer, [("profiles", json.dumps({"root": "new", "file": "", "steps": steps}))])[0]
        file = written[written.index("{\n"):]
        steps = [{"do": "status", "user": "user"}, {"do": "verify", "user": "user", "pin": "4321"}]
        read = run(reader, [("profiles", json.dumps({"root": "new", "file": file, "steps": steps}))])[0]
        expected = ['{"hasPin":true,"lockedUntilMs":null,"remainingAttempts":4,"userId":"user"}',
                    '{"lockedUntilMs":null,"ok":true,"remainingAttempts":5}']
        assert read.split("\n")[:2] == expected, read
        assert read[read.index("{\n"):] == file.replace('"failedAttempts": 1', '"failedAttempts": 0'), read
    print("new PINs: each program reads the other's file")


def discord(rng):
    """Parameters of an activity."""
    kinds = ["queued", "starting", "streaming", "streaming", "Streaming", "", 1, None]
    fields = {"gameName": ["Example Game", " \u00a0Caf\u00e9\u3000", "", "  ", "\U0001f3ae" * 130, "x" * 127 + " \u2026y", 5, None],
              "kind": kinds, "queuePosition": [0, 1, 14, 2**63, -1, 1.0, "3", None],
              "startTimestampMs": [0, 999, 1528245984000, 2**64 - 1, -5, 1.5, "1", None],
              "gameImageUrl": ["https://img.example/a", "http://img.example/a", "https://", "https://a\nb", "https://a\rb",
                               "https://" + "a" * 2040, "https://" + "a" * 2041, "https://" + "\u00e9" * 1021, 4, None]}
    return {name: rng.choice(values) for name, values in fields.items() if rng.random() < 0.85}


def cases(rng, count):
    for number in range(count // 4):
        yield "profiles", json.dumps(profiles(rng, number))
    for number in range(count // 4):
        yield "discord", json.dumps(discord(rng))
        yield "analytics", json.dumps(analytics(rng))
        yield "reports", json.dumps(reports(rng, number))
        yield "thanks", json.dumps(thanks(rng))
        yield "media", json.dumps(media(rng, number))
        yield "artwork", json.dumps(artwork(rng, number))
        yield "push-config", json.dumps({"root": f"push-{number}", **fake_push.config_file(rng)})
    for operation, fields in FIELDS.items():
        for _ in range(count // 4):
            yield operation, json.dumps(document(rng, fields))
    for number in range(count // 10):
        yield "log-files", json.dumps(log_files(rng, number))
    for request in large_logs():
        yield "log-files", json.dumps(request)
    for _ in range(count):
        text = rng.choice((line, line, line, arbitrary))(rng)
        for operation in ("redact-trace", "redact-480", "redact-20", "clean-48"):
            yield operation, text
        yield "timestamp", timestamp(rng)
    for size in (479, 480, 481, 4095, 4096, 4097, 20000):
        for unit in ("x", "\u00e9", "\U0001f3ae", "a ", "token=1 ", "\"token\": \"\\\""):
            yield "failure-reason", (unit * size)[:size]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--cases", type=int, default=50000)
    parser.add_argument("--only")
    options = parser.parse_args()
    # Says where a comparison hangs, instead of leaving that to the time limit of a CI job.
    faulthandler.dump_traceback_later(1500, exit=True)
    requests = [case for case in cases(random.Random(options.seed), options.cases) if options.only in (None, case[0])]
    failures, broken = {}, False
    for operation in dict.fromkeys(operation for operation, _ in requests):
        chosen = [request for request in requests if request[0] == operation]
        try:
            rust, blood = (run(program, chosen) for program in (options.rust, options.blood))
        except RuntimeError as error:
            print(f"{operation}: {error}")
            broken = True
            continue
        if not len(rust) == len(blood) == len(chosen):
            sys.exit(f"{len(chosen)} requests, {len(rust)} Rust answers, {len(blood)} Blood answers")
        for (_, text), expected, actual in zip(chosen, rust, blood):
            if operation == "profiles":
                expected, actual = settled(text, expected), settled(text, actual)
            if expected != actual:
                failures.setdefault(operation, []).append((text, expected, actual))
        print(f"{operation}: {len(chosen) - len(failures.get(operation, []))}/{len(chosen)} equal")
    for operation, found in failures.items():
        for text, expected, actual in sorted(found, key=lambda item: len(item[0]))[:4]:
            at = next((i for i, pair in enumerate(zip(expected, actual)) if pair[0] != pair[1]), 0)
            show = slice(max(at - 80, 0), at + 200)
            print(f"{operation} {text[:1500]!r}\n  differs at {at}\n  rust  {expected[show]!r}\n  blood {actual[show]!r}")
    cross_checks(options.rust, options.blood)
    if options.only in (None, "discord"):
        broken |= fake_discord.compare(lambda program, request: run(program, [("discord-live", json.dumps(request))])[0], options.rust, options.blood)
    if options.only in (None, "push"):
        broken |= fake_push.messages(random.Random(options.seed), run, options.rust, options.blood, options.cases // 4)
        broken |= fake_push.compare(lambda program, operation, request: run(program, [(operation, json.dumps(request))])[0], options.rust, options.blood)
    sys.exit(1 if failures or broken else 0)


main()
