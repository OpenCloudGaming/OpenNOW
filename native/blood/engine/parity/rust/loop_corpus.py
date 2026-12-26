"""Generates the cases for the session loop's handlers, the input packets and the context checks."""
import json
import random

R = random.Random(8291)
U32, U64 = 4294967295, 18446744073709551615
WORDS = ["", "x", "D3D11VA", "FFmpeg software/Vulkan", "quote \" and \\ slash", "line\nbreak", "\u00e9\U0001f980", "\u0001\u007f"]
ADDRESSES = ["192.0.2.1:5004", "0.0.0.0:0", "[2001:db8::1]:65535", "[::1]:1", "[::ffff:1.2.3.4]:80", "[::]:9"]
DROPS = ["Paused", "Stopped", "RecoveryRequired", "AuthenticationFailed", "ReplayRejected", "Unsupported", "AwaitingStartOfFrame", "FrameDiscontinuity",
         "MalformedFrameHeader", "MissingAnnexBStartCode", "MalformedRedAudio", "MediaConsumerBackpressured", "MediaConsumerClosed"]
PARSE = ["TooShort", "InvalidVersion", "InvalidCsrcLength", "InvalidExtensionLength", "MissingAuthenticationTag", "InvalidPadding", "MissingNvVideoHeader"]
CODES = [0, 1, 0x80030000, 0x80030006, 0x8003001A, 0x80030023, 0x80110000, 0x80110001, 0x80110002, 0xC0F52003, 0xC0F52001, U32]


def emit(*case):
    print(json.dumps(case, ensure_ascii=False))


def flag(): return R.random() < 0.5
def big(top): return R.choice([0, 1, 2, top, top - 1, R.randint(0, top), R.randint(0, min(top, 1000))])
def word(): return R.choice(WORDS + ["é" * R.choice([1, 239, 240, 300]), "a" * R.choice([238, 239, 240, 300])])
def idle(): return R.choice([0, 1, 999, 1000, 1500, 999999, 1000000, 1250000, 800000000, 999999999, 1000000000, 1000000001, 8000000000, 8012345678, 61000000000, R.randint(0, 10**12)])


def drop():
    kind = R.choice(DROPS + ["UnexpectedSource", "MalformedRtp", "UnexpectedPayloadType", "UnexpectedSsrc", "StaleRtpPacket", "DuplicateRtpPacket", "InvalidLastPacketPayloadLength", "AccessUnitTooLarge"] * 2)
    values = {"UnexpectedSource": lambda: [R.choice(ADDRESSES), R.choice(ADDRESSES)], "MalformedRtp": lambda: [R.choice(PARSE)], "UnexpectedPayloadType": lambda: [big(255), big(255)],
              "UnexpectedSsrc": lambda: [big(U32), big(U32)], "StaleRtpPacket": lambda: [big(U64)], "DuplicateRtpPacket": lambda: [big(U64)],
              "InvalidLastPacketPayloadLength": lambda: [big(U64), big(U64), big(U64)], "AccessUnitTooLarge": lambda: [big(U64)]}
    return [kind] + values.get(kind, list)()


def cause():
    return R.choice([["requested"], ["controller"], ["gate"], ["media"], ["input"], ["hid"], ["random"], ["webrtc", "poll", R.choice(["sdp", "rtp", "io", "dtls", "other"])]]
                    + [["socket", "recv", *R.choice([[104, "ConnectionReset"], [111, "ConnectionRefused"], [110, "TimedOut"], [101, "NetworkUnreachable"], [None, "ConnectionReset"]])]] * 3)


def event():
    ending = R.random() < 0.08
    if ending:
        return R.choice([["stopped", cause()], ["dropped", ["MediaConsumerClosed"]], ["ended", R.choice(CODES), R.choice([None, 0, 1, 53, 65535, big(65535)]), R.choice([0x34, 0x35, 0x3D, 0x44, big(U32)]), flag(), R.choice(CODES)]])
    return R.choice([
        ["ready", R.choice(["ice", "dtls", "sctp"])], ["input", big(65535)], ["no-input", word()], ["user"], ["text", word()], ["timer", big(255), big(U32), flag()], ["microphone", word()],
        ["cursor", [big(255) for _ in range(R.randint(0, 6))]], ["capture", flag()], ["dropped", drop()], ["dropped", drop()], ["gap", big(U64), big(U64)], ["stall", idle(), R.choice([None, big(U32)]), flag()],
        ["resumed"], ["running"], ["paused"], R.choice([["lost"], ["timeout", idle()], ["progress", idle(), R.choice([None, big(U32)])]]),
    ])


def stage(): return R.choice([None, [big(U32) for _ in range(3)]])
def timings(): return [stage(), stage()] + [big(U32) for _ in range(6)] + [R.randint(1, 3), big(U32), big(U64)]


def feedback():
    color = lambda: R.choice(["8bit_420", "8bit_444", "10bit_420", "10bit_444"])
    return R.choice([
        ["accepted", R.choice([None, big(U32)]), big(U32), flag()], ["playback", word()], ["fallback", word(), word(), word()], ["color", color(), color()], ["keyframe", word()],
        ["decoder", R.choice(["h264", "h265", "av1", "opus"]), word()], ["audio", word(), big(U32)], ["no-audio", word(), word(), big(U64)], ["output", word()], ["device", word(), flag(), R.choice([None, word()])],
        ["timings", timings()],
    ])


def step():
    roll = R.random()
    return ["replace"] if roll < 0.02 else ["event", event()] if roll < 0.6 else ["feedback", feedback()]


def maybe(values, chance=0.6): return {k: R.choice(v) for k, v in values.items() if R.random() < chance}


def context():
    profile = maybe({
        "codec": ["H264", "h265", "HEVC", " av1 ", "AV1", "VP9", "", None, 5, "\u00a0H265"], "colorQuality": ["8bit_420", "8bit_444", "10bit_420", "10bit_444", " 10BIT_420", "", None, 7],
        "enableHdr": [True, True, False, None, 1, "true"], "enableHdrSource": ["server", "request", None], "bitDepthSource": ["request", "finalized", "server", "guess", None, 3],
        "chromaFormatSource": ["finalized", "", None], "resolution": ["1920x1080", "3840X2160", "4096x2304", "4097x1080", "48x47", "axb", "1920x1080x1", " 1920x1080", "+1920x1080", None],
        "fps": [0, 30, 60, 240, 360, 361, U32, U32 + 1, -1, 59.94, 60.0, "60", None], "enableCloudGsync": [True, False, None]})
    settings = maybe({
        "codec": ["H264", "H265", "AV1", "x", None], "colorQuality": ["8bit_420", "8bit_444", "10bit_420", "10bit_444", None], "resolution": ["2560x1440", "1x1", "", None],
        "fps": [60, 120, -5, 1.5, None], "maxBitrateMbps": [0, 0.22, 0.2200005, 1, 33.3333333, 75, 200, 200.1, -3, 1e300, "75", None], "enableCloudGsync": [True, False, 1],
        "nativeCloudGsyncMode": ["disabled", "forced", "auto", "x", None], "audioOutputDevice": ["", "", "speakers", "a\0b", "é" * 512, "é" * 513, "x" * 1024, "x" * 1025, " ", None, 1]}, 0.45)
    session = {"sessionId": R.choice(["seat"] * 14 + ["", " ", "\u00a0", "\u200b", None, 5]), "serverIp": R.choice(["host"] * 14 + ["", "\t", "\u2003", None])}
    roll = R.random()
    if roll < 0.8: session["negotiatedStreamProfile"] = profile
    elif roll < 0.9: session["negotiatedStreamProfile"] = R.choice([None, [], "x", 5])
    if R.random() < 0.5:
        session["mediaConnectionInfo"] = R.choice([{"ip": R.choice(["203.0.113.20", "203.0.113.20", " ", ""]), "port": R.choice([5004, 1, 0, 65535, 65536, U32, U32 + 1, -1, 1.0, "5", None]), "usage": 17}, None, {}, {"ip": "x"}, []])
    value = {"session": session, "settings": R.choice([settings] * 20 + [[], None, "x"]), "shortcuts": R.choice([{}] * 20 + [[], None, 5])}
    if R.random() < 0.02: value.pop(R.choice(list(value)))
    return R.choice([value] * 60 + [None, [], "x", {}])


def packet():
    i16 = lambda: R.choice([0, 1, -1, 32767, -32768, R.randint(-32768, 32767)])
    return R.choice([["key", big(65535), big(65535), flag()], ["move", i16(), i16()], ["absolute"] + [big(65535) for _ in range(4)], ["button", big(255), flag()], ["wheel", i16(), i16()],
                     ["gamepad", big(255), big(65535), big(65535), big(255), big(255), i16(), i16(), i16(), i16()]])


# Whole microseconds, as the receiver measures. Rust reads longer decimals from JSON inexactly.
def millis(): return R.choice([None, [R.choice([0.0, 0.001, 1.5, 16.667, R.randint(0, 10**7) / 1000]) for _ in range(3)]])


def command(live):
    path = R.choice(["/tmp/none/a.mkv", "a.mkv", "/tmp/a.mp4", "/tmp/a.MKV", "/tmp/.mkv", "/tmp/a.mkv/", "/tmp/a.b.mkv", "", None, 5, "/", "/tmp/a.mkv/..", "/tmp/a.mkv/.", "/tmp//.a.mkv"])
    value = {"id": R.choice(["a", "", "é", 5] + ["b"] * 12), "type": R.choice([
        "hello", "audioDevices", "setAudioMuted", "nvst-unbind", "nvst-send", "nvst-send", "start", "start", "input-paused", "surface", "stats-toggle", "fullscreen-toggle", "anti-afk-pulse",
        "recording-start", "recording-start", "recording-stop", "clip-save", "clip-save", "replay-stop", "microphone-set", "microphone-toggle", "bitrate", "update-shortcuts", "stop", "shutdown", "Hello", "", "offer"])}
    value.update(maybe({
        "protocolVersion": [8, 8, 7, 0, U64, -1, "8", None], "muted": [True, False, None, 1], "paused": [True, False, None, "x"], "enabled": [True, False, None, 1],
        "surface": [{}, {"visible": True, "rect": {"x": 0, "y": 0, "width": 10, "height": 10}}, None, 5], "reason": ["done", "", None, 5], "recovery": [True, False, True, 1],
        "host": ["host", "", None], "port": [1, 65535, 65536, None], "outputPath": [path], "maxBitrateKbps": [1, None],
        "payloadBase64": ["", "AA==", "AAA=", "AAAA", "AA", "AB==", "AAB=", "A", "AA=A", "AAAA====", "A A=", "AA==\n", "-_==", "é", "=", "AAAAA===", None]}, 0.5))
    if value["type"] == "start":
        # A start that every check lets through would reach the network, so an idle engine never gets one.
        value["context"] = context() if live else R.choice([None, {}, {"session": {"sessionId": "", "serverIp": "host"}, "settings": {}, "shortcuts": {}}])
    return value


def commands():
    media, live, out = flag(), flag(), []
    connected = live
    for _ in range(R.randint(1, 8)):
        value = command(live)
        out.append(json.dumps(value))
        live = live and value["type"] not in ("stop", "shutdown")
    return media, connected, out


for _ in range(6000):
    emit("commands", *commands())
for _ in range(60000):
    emit("session", R.choice([None, "start-1"]), R.choice([None, None, None, word()]), [step() for _ in range(R.randint(1, 12))])
    emit("context", context())
    emit("context", context())
    emit("packet", packet(), big(U64))
    emit("tune", R.randint(-32768, 32767), R.choice([0, 1, -1, 32767, -32768, R.randint(-300, 300), R.randint(-32768, 32767)]), R.choice([1.0, 0.1, 3.0, R.uniform(0.1, 3.0)]), R.choice([1.0, 150.0, R.uniform(1.0, 150.0)]))
for _ in range(3000):
    emit("speed", big(U32), flag())
    emit("stages", [millis(), millis(), millis()] + [big(U32) for _ in range(9)])
    emit("timings", timings())
