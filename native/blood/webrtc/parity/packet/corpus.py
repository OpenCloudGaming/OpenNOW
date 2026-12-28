#!/usr/bin/env python3
"""Writes packetizing cases for packet.blood and parity.rs: corpus.py SEED COUNT, or corpus.py bench."""
import random
import sys

H264_KINDS = [1, 1, 1, 5, 5, 6, 7, 8, 9, 12, 24, 28, 0, 30]
H265_KINDS = [1, 1, 1, 0, 19, 20, 21, 16, 32, 33, 34, 35, 38, 39, 48, 49, 50, 63]


def hexed(data):
    return bytes(data).hex() or "-"


def body(rng, size):
    """Bytes with enough zeros and ones to hold start codes by chance."""
    if rng.random() < 0.3:
        return bytes(rng.choice([0, 0, 0, 1, 2, 255]) for _ in range(size))
    return rng.randbytes(size)


def size(rng, mtu):
    return max(0, rng.choice([rng.randint(0, 8), rng.randint(1, 60), rng.randint(1, 400), mtu + rng.randint(-6, 6),
                              2 * mtu + rng.randint(-8, 8), rng.randint(1, 4 * mtu)]))


def header(rng, codec, kind=None):
    if codec in ("h264", "avc"):
        return bytes([(rng.choice([0, 0x20, 0x40, 0x60]) | (rng.choice(H264_KINDS) if kind is None else kind))])
    kind = rng.choice(H265_KINDS) if kind is None else kind
    return bytes([kind << 1 | (rng.random() < 0.05), rng.choice([1, 1, 2, 0x81, 0xFF])])


def nal(rng, codec, length, kind=None):
    return header(rng, codec, kind) + body(rng, length)


def frame(rng, codec, mtu):
    if codec in ("opus", "pcmu"):
        return body(rng, size(rng, mtu))
    units = [nal(rng, codec, size(rng, mtu)) for _ in range(rng.choice([1, 1, 1, 2, 3, 5]))]
    if rng.random() < 0.4:
        kinds = (7, 8, 5) if codec in ("h264", "avc") else (32, 33, 34, 19)
        units = [nal(rng, codec, rng.randint(0, 40), kind) for kind in kinds[:-1]] + [nal(rng, codec, size(rng, mtu), kinds[-1])]
    if rng.random() < 0.15:
        return units[0]
    out = body(rng, rng.randint(0, 5)) if rng.random() < 0.05 else b""
    for unit in units:
        out += b"\0" * rng.choice([2, 3, 3, 3, 4, 7]) + b"\1" + unit
    return out


def packets(rng, codec, mtu, slices=None):
    """One frame as a sender could cut it, without using either packetizer."""
    if codec == "test":
        return [bytes([1])] + [bytes([rng.choice([2, 3, 4]), rng.choice([2, 7, 5, 5, 5])]) for _ in range(rng.choice([0, 0, 1, 3]))] + [
            bytes([rng.choice([2, 1]), 9])]
    if codec in ("opus", "pcmu"):
        return [body(rng, rng.randint(0, 60))]
    donl = codec == "h265d"
    number = rng.randrange(65536)
    out = []
    kinds = {"h264": [1, 5], "avc": [1, 5]}.get(codec, [1, 19])
    for _ in range(slices or rng.choice([1, 1, 2])):
        roll = rng.random()
        if codec in ("h264", "avc"):
            if roll < 0.2:
                out.append(b"\x78" + b"".join(len(u).to_bytes(2, "big") + u for u in (nal(rng, codec, rng.randint(0, 20), k) for k in (7, 8))))
            unit = nal(rng, codec, size(rng, mtu), rng.choice(kinds))
            head, data = unit[:1], unit[1:]
            if len(unit) <= mtu:
                out.append(unit)
                continue
            pieces = [data[i:i + mtu - 2] for i in range(0, len(data), mtu - 2)]
            for i, piece in enumerate(pieces):
                bits = (0x80 if i == 0 else 0) | (0x40 if i == len(pieces) - 1 else 0)
                out.append(bytes([head[0] & 0x60 | 28, bits | head[0] & 31]) + piece)
            continue
        if roll < 0.2:
            packet = header(rng, codec, 48)
            for i, kind in enumerate((32, 33, 34)):
                unit = nal(rng, codec, rng.randint(0, 20), kind)
                packet += (number.to_bytes(2, "big") if i == 0 else b"\0") if donl else b""
                packet += len(unit).to_bytes(2, "big") + unit
            out.append(packet)
        elif roll < 0.25:
            extra = rng.randbytes(rng.choice([0, 1, 3, 31]))
            fields = rng.choice(kinds) << 9 | len(extra) << 4 | (8 if len(extra) >= 3 else 0)
            out.append(header(rng, codec, 50) + fields.to_bytes(2, "big") + extra + body(rng, rng.randint(0, 40)))
        unit = nal(rng, codec, size(rng, mtu), rng.choice(kinds))
        head, data = unit[:2], unit[2:]
        if len(unit) <= mtu:
            out.append(head + (number.to_bytes(2, "big") if donl else b"") + data)
            continue
        pieces = [data[i:i + mtu - 3] for i in range(0, len(data), mtu - 3)]
        for i, piece in enumerate(pieces):
            bits = (0x80 if i == 0 else 0) | (0x40 if i == len(pieces) - 1 else 0)
            numbered = number.to_bytes(2, "big") if donl and i == 0 else b""
            out.append(bytes([head[0] & 0x81 | 49 << 1, head[1], bits | head[0] >> 1 & 63]) + numbered + piece)
    return out


def damage(rng, packet):
    data = bytearray(packet)
    roll = rng.random()
    if roll < 0.4:
        return bytes(data[:rng.randint(0, min(len(data), rng.choice([4, 8, 2000])))])
    if roll < 0.5:
        return rng.randbytes(rng.randint(0, 12))
    for _ in range(rng.randint(1, 3)):
        if data:
            data[rng.randrange(min(len(data), rng.choice([1, 2, 3, 6, 2000])))] = rng.choice([0, 1, 0x80, 0xFF, rng.randrange(256)])
    return bytes(data)


def pack_case(rng):
    codec = rng.choice(["h264", "h264", "h265", "h265", "h265d", "opus", "pcmu"])
    mtu = rng.choice([1200, 1200, 1100, 1400, 300, 100, 50, rng.randint(0, 20)])
    return ["pack", codec, mtu] + [hexed(frame(rng, codec, max(mtu, 8))) for _ in range(rng.randint(1, 6))]


def depack_case(rng):
    codec = rng.choice(["h264", "h264", "avc", "h265", "h265", "h265d", "opus", "pcmu"])
    line = ["depack", codec]
    worst = rng.choice([0, 0.1, 0.5])
    for _ in range(rng.randint(1, 4)):
        for packet in packets(rng, codec, rng.choice([20, 60, 300, 1200])):
            line.append(hexed(damage(rng, packet) if rng.random() < worst else packet))
    return line


def buffer_case(rng):
    codec = rng.choice(["test", "test", "h264", "h264", "h265", "h265", "h265d", "avc", "opus", "pcmu"])
    hold = rng.choice([0, 1, 2, 3, 3, 15, 15, 30])
    seq = rng.choice([0, 1, 65_530, 65_536 * 7 - 6, 2 ** 32 - 5, rng.randrange(2 ** 40)])
    time = rng.choice([0, 2 ** 32 - 3_000, rng.randrange(2 ** 32)])
    loss, late, double, harm = (rng.choice([0, 0, 0.05, 0.2]) for _ in range(4))
    marked, padded = rng.choice([1, 1, 0.5, 0]), rng.choice([0, 0, 0.1, 0.6])
    sent = []
    for _ in range(rng.randint(1, 25)):
        if rng.random() < padded:
            for _ in range(rng.choice([1, 2, 5, 40])):
                sent.append((len(sent), f"x,{seq},{time},{len(sent)}"))
                seq += 1
        cut = packets(rng, codec, rng.choice([20, 60, 300]))
        for i, packet in enumerate(cut):
            if rng.random() < harm:
                packet = damage(rng, packet)
            if rng.random() < 0.02:
                time += 1
            arrival = len(sent)
            marker = int(i == len(cut) - 1 and rng.random() < marked)
            op = f"p,{seq},{time},%d,{marker},{hexed(packet)}"
            seq += 1
            if rng.random() < loss:
                if rng.random() < 0.5:
                    sent.append((arrival + rng.choice([3, 10, 40]), op % arrival))
                continue
            sent.append((arrival + (rng.choice([1.5, 2.5, 6.5]) if rng.random() < late else 0), op % arrival))
            if rng.random() < double:
                sent.append((arrival + rng.choice([0, 3, 20]), (op if rng.random() < 0.7 else op.replace(",1,", ",0,")) % arrival))
        time += rng.choice([750, 750, 750, 0, 3_000])
    sent.sort(key=lambda s: s[0])
    line, often = ["buffer", codec, hold], rng.choice([1, 1, 0.3, 0.05])
    for _, op in sent:
        line.append(op)
        if rng.random() < often:
            line.append("o")
    return line + ["o"]


def payload_case(rng):
    codec = rng.choice(["h264", "h265", "h265d", "opus", "pcmu"])
    audio = int(codec in ("opus", "pcmu"))
    start = rng.choice([0, rng.randrange(2 ** 40)])
    return ["payload", codec, rng.choice([1200, 300, 60]), audio, rng.randint(0, 1), start, rng.choice([1, 65_534, rng.randrange(2 ** 33)])] + [
        hexed(frame(rng, codec, 300)) for _ in range(rng.randint(1, 5))]


def bench_cases(rng):
    """4K at 120 frames and 100 Mbps: 104 kB a frame in four slices, as sent and then with 1% of packets late."""
    for codec in ("h264", "h265"):
        for late in (0, 0.01):
            seq, sent = 65_000, []
            for number in range(240):
                cut = []
                for _ in range(4):
                    head = b"\x61" if codec == "h264" else b"\x02\x01"
                    data = rng.randbytes(26_000)
                    room = 1_200 - len(head) - 1
                    pieces = [data[i:i + room] for i in range(0, len(data), room)]
                    for i, piece in enumerate(pieces):
                        bits = (0x80 if i == 0 else 0) | (0x40 if i == len(pieces) - 1 else 0)
                        cut.append((bytes([0x7C, bits | 1]) if codec == "h264" else bytes([0x62, 1, bits | 1])) + piece)
                for i, packet in enumerate(cut):
                    order = len(sent) + (rng.choice([5.5, 40.5, 200.5]) if rng.random() < late else 0)
                    sent.append((order, f"p,{seq},{number * 750},{len(sent)},{int(i == len(cut) - 1)},{packet.hex()}"))
                    seq += 1
            yield ["buffer", codec, 15] + [op for _, op in sorted(sent, key=lambda s: s[0])]


def main():
    if sys.argv[1] == "bench":
        lines = bench_cases(random.Random(1))
    else:
        rng = random.Random(int(sys.argv[1]))
        makers = [pack_case, depack_case, buffer_case, buffer_case, buffer_case, payload_case]
        lines = (makers[i % len(makers)](rng) for i in range(int(sys.argv[2])))
    for line in lines:
        print(*line)


main()
