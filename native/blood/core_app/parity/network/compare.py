#!/usr/bin/env python3
"""Compares the Rust and Blood parity programs on generated and malformed inputs.

usage: compare.py RUST_PROGRAM BLOOD_PROGRAM [--seed N] [--cases N]
"""
import argparse
import json
import random
import struct
import subprocess
import sys

SCHEMES = ["http", "https", "socks4", "socks5", "HTTP", "SOCKS5", "ftp", "ws", "socks5h", "socks4a", "file", "a+b", "1http", ""]
HOSTS = ["proxy.example", "Proxy.Example", "127.0.0.1", "127.1", "0x7f.1", "0177.0.0.1", "256.1.1.1", "1.2.3.4.5", "[::1]",
         "[2001:DB8::1]", "[::ffff:1.2.3.4]", "[::1", "::1", "b\u00fccher.example", "xn--bcher-kva.example", "\u4f8b\u3048.jp",
         "ex%41mple.com", "ex%zzmple", "a b", "a_b", "a..b", "a.", ".", "-a-", "stra\u00dfe.de", "\uff21.com", "a\u00adb.com",
         "xn--a", "xn--", "localhost", "LOCALHOST", "a%00b", "a<b", "a^b", "a|b", "%31%32%37.1", "4294967295", "4294967296", "0",
         "1.", "1.2.", "[1:2:3:4:5:6:7:8]", "[::1%25eth0]", "a" * 64 + ".com", ""]
# Rust refuses these for IDNA's right-to-left and joiner rules, which Blood has no tables for.
UNCHECKED_HOSTS = ["\u200d.com", "\u0661.com", "\u05d0a.com", "a\u05d0.com", "xn--1ug.com", "xn--a-zhc.com"]
PORTS = [":8080", ":80", ":443", ":1080", ":0", ":65535", ":65536", ":", "", ":08080", ":+80", ":8 0", ":x", ":80 ", ":\t81", ":21"]
USERS = ["", "", "", "user@", "user:secret@", ":secret@", ":@", "@", "user:@", "us%40er:p%3Aw@", "us er:p w@", "a@b@", "a:b:c@",
         "\u00e9:\u20ac@", "u;=[]^|:p`{}'@", "u%:p%2@"]
TAILS = ["", "", "", "/", "//", "/path", "?", "?a=b", "#", "#x", "/?", "/#", "/.", "/..", "/a/..", "\\", "/%2e", "\\a", "/ ", "\n"]
SPACE = ["", "", "", " ", "\t", "\n", "\u00a0", "\u3000", "\x00", "\x1f", "\u200b", "\ufeff", "\u0085"]
QUERY = ["a", "b", "=", "&", "+", "%20", "%2", "%", "%zz", "%C3%A9", "%ff", "%e2%82", "\u00e9", " ", "'", "\"", "*", "~", ";", "/", "?", "1",
         "platform", "error", "%F0%9F%8E%AE", "\U0001f3ae", "%00"]
STORES = ["STEAM", "steam", "GOG", "gog", "Ubisoft Connect", "UPLAY", "ubisoft", "battle-net", "BLIZZARD", "BATTLENET", "Epic Games Store",
          "EPIC", "XBOX", "GAIJIN", "NEW_STORE", "", " ", " gog ", "\u00a0GOG\u3000", "g\u00f6g", "battle net", "epic--games"]
JUNK = [None, True, False, 0, 1, -1, 5, 1.5, "", " ", "x", [], {}, [1], {"a": 1}, 65535, 65536, 2**63, 2**64 - 1, "null"]
STATES = [None, "", "SYNC_SUCCESS", "SYNC_DENIED", "sync_success", "NEW", 1, True, {}]


def pick(rng, *values):
    return rng.choice(values)


def address(rng):
    if rng.random() < 0.05:
        return arbitrary(rng)
    scheme = rng.choice(SCHEMES) + rng.choice(["://", "://", "://", "://", "://", ":", ":/", ":///", "", ":\\\\"])
    return rng.choice(SPACE) + rng.choice([scheme, scheme, scheme, ""]) + rng.choice(USERS) + rng.choice(HOSTS) + rng.choice(PORTS) \
        + rng.choice(TAILS) + rng.choice(SPACE)


def good_url(rng):
    tail = "".join(rng.choice(QUERY) for _ in range(rng.randint(0, 9)))
    return f"{pick(rng, 'http', 'https', 'HTTPS')}://{rng.choice(HOSTS)}{rng.choice(PORTS)}{pick(rng, '', '/', '/a/b', '/a b/../c', '/zone/')}" \
        + pick(rng, "", "?", "?" + tail, "?" + tail) + pick(rng, "", "", "#", "#f a?b=c")


def arbitrary(rng):
    points = [rng.choice((rng.randrange(0x80), rng.randrange(0x800), rng.randrange(0x3100), rng.randrange(0x110000)))
              for _ in range(rng.randint(0, 30))]
    return "".join(chr(point) for point in points if not 0xD800 <= point <= 0xDFFF)


def tag(rng):
    word = lambda: "".join(rng.choice("abzABZ019_-\u00e9 ") for _ in range(rng.randint(0, 10)))
    return pick(rng, "auto", "AUTO", "system", "en_US", "es_419", "zh_Hant_TW", "sr-Latn-RS", "en__US", "en_", word(), word() + "_" + word(),
                "ab" + "_abcdefgh" * rng.randint(5, 8), "ab" + "_abcdefg" * 7 + "x" * rng.randint(0, 9))


def keyboard(rng):
    return pick(rng, "en-US", "en-GB", "es-ES", "es-ES_tradnl", "ja-JP", "Japanese106", "ja-106", "m-us", "EN-US", "", None, 3)


def date(rng):
    two = lambda: pick(rng, "00", "01", "02", "09", "10", "12", "13", "23", "24", "28", "29", "30", "31", "59", "60", "61", "5", "a1", " 1")
    good = lambda: pick(rng, "01", "02", "04", "12", "11")
    year = pick(rng, "2026", "2026", "2024", "1900", "2000", "0000", "9999", "1969", "226", "20260", "+202", "-001")
    zone = pick(rng, "Z", "Z", "z", "+00:00", "-00:00", "+02:00", "-11:30", "+23:59", "+24:00", "+99:59", "+01:60", "+0100", "+01", "\u221201:00",
                "\u221224:00", "", " Z", "ZZ", "+01:00 ", "+1:00", "+01-00", "+01 :00", "+01: 00", "+01::00", "-99:00", "UTC", "+01:0", "+ab:cd")
    fraction = pick(rng, "", "", ".", ".1", ".123", ".999999999", ".1234567891234", ".x", ",5", ".0000000001")
    month, day, hour, minute, second = (two() if rng.random() < 0.15 else good() for _ in range(5))
    if rng.random() < 0.1:
        second = "60"
    if rng.random() < 0.15:
        day = pick(rng, "28", "29", "30", "31")
    text = f"{year}{pick(rng, *'-' * 12, '/')}{month}-{day}{pick(rng, *'TTTTTTt  _')}{hour}:{minute}{pick(rng, *':' * 12, '.')}{second}{fraction}{zone}"
    if rng.random() < 0.05:
        cut = rng.randint(0, len(text))
        text = text[:cut] + pick(rng, "", "\u00e9", "x", "0") + text[cut + 1:]
    return text


def varint(number):
    out = bytearray()
    while number >= 0x80:
        out.append(number & 0x7F | 0x80)
        number >>= 7
    return bytes(out) + bytes([number])


def message(rng):
    if rng.random() < 0.1:
        return rng.randbytes(rng.randint(0, 40))
    out = bytearray()
    for _ in range(pick(rng, 0, 1, 3, 5, 9, 20, 63, 64, 65)):
        number, kind = pick(rng, 1, 2, 10, 12, 13, 13, 11, rng.randrange(0, 24), 2**29 - 1, 2**32), pick(rng, 0, 0, 0, 1, 2, 2, 5, 5, 3)
        if rng.random() < 0.7:
            kind = {1: 0, 12: 0, 13: 0, 2: 2, 10: 2, 11: 5}.get(number, kind)
        out += varint(number << 3 | kind)
        if kind == 0:
            out += pick(rng, varint(rng.randrange(2000)), varint(rng.randrange(2**64)), b"\x80" * rng.randint(1, 10) + b"\x01", b"\xff" * 9 + b"\x7f")
        elif kind == 2:
            size = rng.randrange(12)
            out += varint(pick(rng, size, size, size, size, size, size, size, size + 1, 16385, 2**63)) + rng.randbytes(size)
        else:
            out += rng.randbytes({1: 8, 5: 4}.get(kind, 0))
    if rng.random() < 0.1:
        out = out[:rng.randint(0, len(out))]
    return bytes(out)


def reply(rng):
    body = message(rng)
    size = pick(rng, len(body), len(body), len(body), len(body) + 1, 0, 2**32 - 1)
    if rng.random() < 0.4:
        return body
    return (struct.pack("<I", size) + body).ljust(pick(rng, 0, 483, 484, 548, 1472), b"\x5a")


def maybe(rng, target, chance=0.12):
    """Breaks one member of `target` now and then."""
    if isinstance(target, dict):
        for key in list(target):
            if rng.random() < chance:
                if rng.random() < 0.4:
                    del target[key]
                else:
                    target[key] = rng.choice(JUNK)
    return target


def allocation(rng):
    limits = {key: pick(rng, 1, 0, 2.5, -1, 1e300, 0.1, 2**64 - 1, 15.000000000000002) for key in (
        "recommendedBandwidthMBPS", "requiredBandwidthMBPS", "recommendedLatencyMS", "requiredLatencyMS", "recommendedPacketLossPct",
        "requiredPacketLossPct")}
    peer = {"ip": pick(rng, "10.0.0.1", "10.0.0.1", "2001:db8::1", "::", "::ffff:1.2.3.4", "1:0:0:2:0:0:0:3", "01.2.3.4", "1.2.3", "host", "[::1]", "::1%1",
                       "1::2::3", "0:0:0:0:0:0:0:0", "::1.2.3.4", "FE80::A", "1.2.3.4 ", "00001::"),
            "port": pick(rng, 49000, 49000, 1, 65535, 65536, 0, -1, 1.0), "appLevelProtocol": pick(rng, 5, 5, 4, "5", 5.0)}
    session = {"sessionId": pick(rng, "nt-1", "x" * 256, "x" * 257, "\u00e9" * 128, ""), "serverId": "NP-AMS-07",
               "connectionInfo": pick(rng, [maybe(rng, peer)], [maybe(rng, peer), {}], [], maybe(rng, peer)),
               "hmacKey": pick(rng, "k" * 32, "", None, "a\x00b", "k" * 4096, "k" * 4097, "\u00e9"), "netTestThresholds": maybe(rng, limits)}
    return maybe(rng, {"netTestSession": maybe(rng, session, 0.05)}, 0.03)


def store(rng):
    syncing = maybe(rng, {"syncState": rng.choice(STATES), "syncDate": pick(rng, date(rng), None), "totalNumberOfSyncedGfnGames": pick(rng, 5, 0, -3, 2**63, 1.5)})
    expires = pick(rng, "0", "-1", "60", "-2", "-60", "+5", " 5", "5 ", "", "x", "00012", "1_0", "9223372036854775807", "-9223372036854775808",
                   "9223372036854775808", "9223372036854775", "-9223372036854776", "+-5", "-0", "+", "-", 60)
    return maybe(rng, {"store": rng.choice(STORES), "accountLinkingData": maybe(rng, {
        "userDisplayName": pick(rng, "Fixture", "", "\u00e9\n"), "userIdentifier": "id", "expiresIn": expires, "accountSyncingData": syncing})})


def definition(rng):
    features = [maybe(rng, {"__typename": pick(rng, "AccountLinkingSso", "AccountGamesSyncing", "Other", ""), "supported": pick(rng, True, True, False)}, 0.05)
                for _ in range(rng.randint(0, 3))]
    return maybe(rng, {"store": rng.choice(STORES), "label": pick(rng, "Steam", ""), "sortOrder": pick(rng, 1, 0, -4, 1.5), "features": features,
                       "accountLinkingMetadata": pick(rng, None, {}, {"a": 1})}, 0.06)


def connection(rng):
    known = maybe(rng, {"provider": "GOG", "label": "GOG", "sortOrder": 106, "supportsLinking": True, "supportsSync": True, "isRequired": True,
                        "capabilitySource": "success", "features": [1]})
    return [known, store(rng), pick(rng, 1000, 0, 1766683660000, 2**63 - 1, -5), rng.random() < 0.9]


def account(rng):
    return maybe(rng, {"isConnected": pick(rng, True, True, False), "status": pick(rng, "connected", "connected", "expired", "sync_error"),
                       "syncState": rng.choice(STATES), "syncDate": pick(rng, date(rng), "2026-01-01T00:00:00Z", None)})


def region(rng):
    return maybe(rng, {"metroRegion": pick(rng, "NP-AMS-07", " NP-AMS-07 ", "NP-SJC-01", "", " ", "\u00a0x\u3000"), "metroRegionName": pick(rng, "Amsterdam", ""),
                       "isAvailable": pick(rng, True, False), "isRecommendedRegion": pick(rng, True, False)})


def product(rng, nested=True):
    out = {"productType": pick(rng, "STORAGE", "paid", "FREE"), "regions": pick(rng, [], None, [region(rng) for _ in range(rng.randint(0, 5))])}
    if nested:
        out["add_on"] = pick(rng, None, [], [product(rng, False) for _ in range(rng.randint(0, 3))])
    return maybe(rng, out)


def callback(rng):
    names = ["platform", "error", "display_name", "expires_in", "other", "plat%66orm", "PLATFORM"]
    fields = "&".join(rng.choice(names) + pick(rng, "=", "=", "=", "") + pick(rng, "GOG", "gog", "GOG", "STEAM", "", "a+b", "%C3%A9", "%ff", "3600")
                      for _ in range(rng.randint(0, 5)))
    target = pick(rng, "/", "/", "/", "", "/a/b", "/favicon.ico", "@evil/", ":99999/", ":81/", "x/") + pick(rng, "?", "?", "?", "") + fields + pick(rng, "", "", "#x")
    line = pick(rng, "GET ", "GET ", "GET ", "GET  ", "", "\tGET\u3000") + target + pick(rng, " HTTP/1.1\r\n", " HTTP/1.1\r\n", "\n", "", "\r")
    data = (line + "Host: localhost\r\n\r\n").encode()
    return pick(rng, data, data, data, data, rng.randbytes(20), b"", b"\n" + data, data.replace(b"GOG", b"GOG\xff"))


def cases(rng, count):
    yield "keyboards", b""
    for _ in range(count):
        yield "proxy", address(rng)
        yield "proxy-settings", {"sessionProxyEnabled": pick(rng, True, True, False, 1, "true", None), "sessionProxyUrl": pick(rng, address(rng), rng.choice(JUNK))}
        yield "language", tag(rng)
        yield "setting", [pick(rng, "gameLanguage", "keyboardLayout", "other"), pick(rng, tag(rng), keyboard(rng), rng.choice(JUNK))]
        yield "preferences", [good_url(rng), {"gameLanguage": pick(rng, tag(rng), rng.choice(JUNK)), "keyboardLayout": keyboard(rng)}]
        yield "query-pairs", good_url(rng)
        yield "nettest-url", pick(rng, good_url(rng), address(rng))
        yield "decode", message(rng)
        yield "decode-reply", reply(rng)
        yield "seal", [rng.randbytes(pick(rng, 0, 1, 32, 64, 65, 4096, 4097)).hex(), rng.randbytes(rng.randint(0, 40)).hex(), rng.randrange(2**32), rng.randrange(2**32)]
        yield "allocation", allocation(rng)
        yield "date", date(rng)
        yield "connection", connection(rng)
        first = account(rng)
        yield "sync-phase", [first, pick(rng, account(rng), account(rng), first), rng.random() < 0.95]
        yield "provider", maybe(rng, {"provider": rng.choice(STORES), "feature": pick(rng, "supportsLinking", "supportsSync")}, 0.05)
        yield "providers", maybe(rng, {"stores": maybe(rng, {"status": "success", "items": [definition(rng) for _ in range(rng.randint(0, 4))]}, 0.05)}, 0.05)
        yield "locations", [maybe(rng, {"products": [product(rng) for _ in range(rng.randint(0, 4))]}, 0.04), pick(rng, "NP-AMS-07", None, "x", " ")]
    for host in UNCHECKED_HOSTS:
        yield "known-gap", f"http://{host}:8080"
    for _ in range(min(count, 2000)):
        yield "callback", callback(rng)


def encode(payload):
    if isinstance(payload, bytes):
        return payload
    return (payload if isinstance(payload, str) else json.dumps(payload)).encode()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--cases", type=int, default=20000)
    options = parser.parse_args()
    requests = [(operation, encode(payload)) for operation, payload in cases(random.Random(options.seed), options.cases)]
    data = "".join(f"{operation} {payload.hex()}\n" for operation, payload in requests).encode()
    answers = []
    for program in (options.rust, options.blood):
        run = subprocess.run([program], input=data, capture_output=True)
        if run.returncode != 0:
            sys.exit(f"{program} exited {run.returncode}: {run.stderr.decode()[:2000]}")
        answers.append([bytes.fromhex(line).decode() for line in run.stdout.decode().split("\n")[:-1]])
    rust, blood = answers
    if not len(rust) == len(blood) == len(requests):
        sys.exit(f"{len(requests)} requests, {len(rust)} Rust answers, {len(blood)} Blood answers")
    totals, distinct, failures = {}, {}, {}
    for (operation, payload), expected, actual in zip(requests, rust, blood):
        totals[operation] = totals.get(operation, 0) + 1
        distinct.setdefault(operation, set()).add(expected)
        if expected != actual:
            failures.setdefault(operation, []).append((payload, expected, actual))
    for operation, total in totals.items():
        print(f"{operation}: {total - len(failures.get(operation, []))}/{total} equal, {len(distinct[operation])} distinct answers")
    failures.pop("known-gap", None)
    for operation, found in failures.items():
        for payload, expected, actual in sorted(found, key=lambda item: len(item[0]))[:6]:
            print(f"{operation} {payload[:600]!r}\n  rust  {expected[:600]!r}\n  blood {actual[:600]!r}")
    sys.exit(1 if failures else 0)


main()
