"""Generates the cases for diagnostics, signaling, the NVST answer, telemetry and both watchdogs."""
import json
import random

R = random.Random(829)
SPACE = ["", "", "", " ", "\t", "\u00a0", "\u2003", "\u0085", "\x0b"]


def emit(*case):
    print(json.dumps(case, ensure_ascii=False))


def transport():
    values = ["192.0.2.10", "192.0.2.010", "1.2.3", "2001:db8::1", "::ffff:1.2.3.4", "::1%eth0", "fe80::1%3", "[2001:db8::1]", "[::1]:5004",
              "[fe80::1%3]:80", "[fe80::1%x]:80", "[1.2.3.4]", "[", "]", "[]", '"', '"x"', "1.2.3.4:5004", "1.2.3.4:05004", "1.2.3.4:65536", "1.2.3.4:",
              "1.2.3.4:+5", "::1:80", "1.2.3.4 extra", "::1\u00a0x", "seat.example", "5004", "5004-5005", "5004-5020", "5004-5019", "5004-", "-5", "+5-9",
              "5005-5004", "0", "65535", "65535-65536", "65536", "99999999999999999999", "5004 - 5005", "5004\u20035", "", "é", "1=2", "5-6-7"]
    names = ["source", "SOURCE", "X-GS-ServerPort", "x-gs-serverport", "server_port", "token", "", "é"]
    flags = ["unicast", "Multicast", "RTP/AVP", "rtp/avp/udp", "RTP/SAVP", "rtp/savp/udp", "", "secret", "é"]
    parts = []
    for _ in range(R.choice([0, 1, 2, 3, 5, 15, 16, 17, 20, 200])):
        if R.random() < 0.3:
            parts.append(R.choice(SPACE) + R.choice(flags) + R.choice(SPACE))
        else:
            parts.append(R.choice(SPACE) + R.choice(names) + R.choice(SPACE) + "=" + R.choice(SPACE) + R.choice(values) + R.choice(SPACE))
    return "".join(part + R.choice([";", ","]) for part in parts)[: R.choice([10, 60, 5000, 5000, 5000])]


def lines(items):
    return "".join(item + R.choice(["\r\n"] * 6 + ["\n", "\r", "\n\n"]) for item in items)


MASKS = ["0xffffffff", "0xFFFFFFFFF", "0x", "0x+f", "0X1f", "-1", "+5", "128", "4294967295", "4294967296", "", " 7 ", "\u00a07", "x", "-0", "00012", "é"]


def nvst():
    offer = [f"a=ri.{R.choice(['partialReliableThresholdMs', 'hidDeviceMask', 'enablePartiallyReliableTransferHid', 'enablePartiallyReliableTransferGamepad'])}:"
             + R.choice(MASKS + ["44", "65535", "65536", "0"]) for _ in range(R.randint(0, 4))]
    answer = [R.choice(["a=ice-ufrag:u", "a=ice-ufrag: ", "a=ice-pwd:p", "a=ice-pwd: p q ", "a=fingerprint:sha-256 AA:BB", "a=fingerprint:sha-256  ", "a=fingerprint:sha-1 A"])
              for _ in range(R.randint(0, 2))]
    if R.random() < 0.85:
        answer += ["a=ice-ufrag:local", "a=ice-pwd:secret", "a=fingerprint:sha-256 AA:BB"]
    stream = [R.choice([0, 1280, 1920, 3840]), R.choice([720, 1080, 1200]), R.choice([0, 30, 60, 61, 90, 119, 120, 144, 239, 240, 360, 2000]),
              R.choice([0, 999999, 1000000, 4999999, 5000999, 19999000, 20004000, 50000000, 200001000, 4294967295]), R.choice([8, 10])]
    return lines(offer), lines(answer), stream


def signin():
    extra = {}
    if R.random() < 0.97:
        extra["signalingUrl"] = R.choice([
            R.choice(["wss://", "wss://", "wss://", "ws://", "https://", "WSS://", "", "a" * 70 + "://", "w s://", "://", "wss:/"])
            + R.choice(["example.test", "example.test:443", "1.2.3.4", "[::1]:49100", "127.0.0.1:1", "u:p@h", "@h", "", "a b", "a_b", "é.com", "h%41", "h:", "h:1:2", "[::1"])
            + R.choice(["", "/", "/nvst", "/nvst/", "/nvst//", "/nvst/sign_in", "/nvst/sign_in/", "/sign_in", "/x_sign_in", "//", "/é", "/a b", "/a?q=1/", "?q", "?", "#f", "/x#f", "/`", "/a?`", "*"])
        ] * 12 + [" ", "", "\u00a0", "*", "/", "/a", "h", "a", 5, None])
    if R.random() < 0.6:
        extra["signalingReconnect"] = R.choice([True, True, False, 1, "true", None])
    return extra, R.choice(["seat/one", "é b", "a-b_c.d~e", "", "%+&=?#", "\U0001f980"]), R.choice(["peer", "peer one", "peer-00ff"])


def message():
    number = lambda: R.choice(["0", "1", "7", "9", "-1", "1.0", "1e2", "-0", "18446744073709551615", "18446744073709551616", '"1"', "null", "true", "[]"])
    nested = R.choice([
        "BYE", " BYE\n", "\u00a0BYE", "bye", "", "{", "null", "5", '"x"', "[1]", "{}",
        '{"type":"offer","sdp":"v=0\\r\\n"}', '{"type":"offer","sdp":""}', '{"type":"offer","sdp":5}', '{"type":"offer"}', '{"type":"answer","sdp":"x"}',
        '{"type":"offer","candidate":"c","sdp":"a"}', '{"type":"offer","type":"x","candidate":"dup"}',
        '{"candidate":%s,"sdpMid":%s,"sdpMLineIndex":%s,"usernameFragment":%s,"other":1}' % (
            R.choice(['"candidate:1"', '""', "null", "5", '"\\u00e9\\n"']), R.choice(["null", '"0"', '"video"', "0", "{}"]),
            R.choice(["null", "0", "2", "65535", "65536", "-1", "1.0", '"0"']), R.choice(["null", '"uf"', "1"])),
        '{"candidate":"c"}', '{"candidate":"c","sdpMid":null}', '{"candidate":"c","sdpMid":"a"}', '{"candidate":"%s"}' % ("x" * R.choice([4096, 4097])),
        '{"candidate":"%s"}' % ("é" * R.choice([2048, 2049])),
    ])
    members = []
    if R.random() < 0.5: members.append('"ackid":' + number())
    if R.random() < 0.3: members.append('"peer_info":' + R.choice(['{"id":%s,"name":"me"}', '{"id":%s,"name":"other"}', '{"id":%s}', '[%s]', '{"name":"me","x":%s}']) % number())
    if R.random() < 0.15: members.append('"hb":' + number())
    if R.random() < 0.15: members.append('"error":' + R.choice(['"peerRemoved"', "null", '"x"', "false", "0", "{}"]))
    if R.random() < 0.7: members.append('"peer_msg":' + R.choice(['{"from":%s,"to":7,"msg":%s}' % (number(), json.dumps(nested)), '{"msg":%s}' % json.dumps(nested, ensure_ascii=False), '{"from":3}', "null", '"x"']))
    R.shuffle(members)
    text = "{" + ",".join(members) + "}"
    return R.choice([text] * 15 + ["not JSON", "[]", "null", text + "x", " " + text + "\n", "\ufeff" + text, '{"ackid":1,"ackid":2}'])


def progress():
    now, published, steps = 1000, R.choice([None, 0, 5]), []
    for _ in range(R.randint(1, 25)):
        now += R.choice([0, 1, 500, 1000, 3999, 4000, 4001, 7999, 8000, 8001, 19999, 20000])
        kind = R.choice(["published", "published", "timings", "timings", "presented"])
        value = None if R.random() < 0.15 else R.randint(0, 3) if kind == "published" else max(0, now - R.choice([0, 1, 500, 5000, 30000]))
        steps.append([kind, value, now])
    return published, steps


def watchdog():
    now, epoch, reports = 60000, 1, []
    maybe = lambda: None if R.random() < 0.2 else max(0, now - R.choice([0, 0, 1, 1000, 3999, 4000, 7999, 8000, 8001, 12000, 30000]))
    held = [None, None, None]
    for _ in range(R.randint(1, 30)):
        now += R.choice([0, 1, 1000, 1000, 3999, 4000, 7999, 8000])
        if R.random() < 0.05: epoch += 1
        for i in range(3):
            if R.random() < 0.25: held[i] = maybe()
        reports.append([epoch, held[0], R.choice([0, 0, 1, 3]), held[1], held[2], R.random() < 0.06, maybe() if R.random() < 0.7 else None, now])
    return reports


for _ in range(20000):
    emit("transport", transport())
    emit("nvst", *nvst())
    emit("signin", *signin())
    emit("signal", "me", [message() for _ in range(R.randint(1, 5))])
    emit("progress", *progress())
    emit("watchdog", watchdog())
for _ in range(2000):
    emit("mouse", [[R.randint(0, 1), c := R.randint(0, 50000), R.choice([c + R.randint(0, 100000), c + R.randint(0, 100000), R.randint(0, 50000)]), R.random() < 0.01]
                   for _ in range(R.choice([0, 1, 5, 100, 600, 900]))])
    emit("media", [[R.choice([0, 1, 999, 1000, 1001, 1337, 2000]), R.randint(0, 400), R.choice([0, 1, R.randint(0, 40000000)]),
                    R.choice([None, 0, R.randint(0, 50000000), 18446744073709551615])] for _ in range(R.randint(1, 6))])
