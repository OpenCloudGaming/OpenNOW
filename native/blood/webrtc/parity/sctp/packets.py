"""Generates SCTP packets, good and bad, and compares how both sides read and rewrite them."""
import random
import struct
import subprocess

TABLE = []
for n in range(256):
    for _ in range(8):
        n = n >> 1 ^ (0x82F63B78 if n & 1 else 0)
    TABLE.append(n)


def crc32c(data):
    c = 0xFFFFFFFF
    for b in data:
        c = c >> 8 ^ TABLE[(c ^ b) & 255]
    return c ^ 0xFFFFFFFF


class Gen:
    def __init__(self, rng):
        self.rng = rng

    def bytes(self, most):
        return self.rng.randbytes(self.rng.randint(0, most))

    def length(self, n):
        return n if self.rng.random() < 0.97 else max(0, n + self.rng.choice([-5, -4, -3, -2, -1, 1, 2, 3, 4, 60000])) & 0xFFFF

    def pad(self, b):
        fill = b"\0" if self.rng.random() < 0.97 else b"\1"
        return b + fill * (-len(b) % 4) if self.rng.random() < 0.97 else b

    def param(self):
        rng = self.rng
        typ = rng.choice([1, 7, 13, 13, 16, 16, 32770, 32771, 32772, 32776, 49152, 5, 12, 0, 32773, 49153, 65535])
        value = self.bytes(12)
        if typ == 13:
            value = rng.randbytes(12) + rng.randbytes(2 * rng.randint(0, 4))
        elif typ == 16:
            value = rng.randbytes(4) + struct.pack(">I", rng.randint(0, 8)) + self.bytes(2)
        elif typ == 32772:
            value = b"".join(struct.pack(">H", rng.choice([1, 3, 1, 3, 1, 3, 0, 2, 9])) for _ in range(rng.randint(0, 3))) + self.bytes(1)
        elif typ == 49152 and rng.random() < 0.7:
            value = b""
        return struct.pack(">HH", typ, self.length(4 + len(value))) + value

    def causes(self):
        out = b""
        for _ in range(self.rng.randint(0, 3)):
            raw = self.bytes(9)
            out += struct.pack(">HH", self.rng.choice([*range(15), 999]), self.length(4 + len(raw))) + raw
        return out

    def chunk(self):
        rng = self.rng
        typ = rng.choice([0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 64, 130, 130, 130, 192, 192, 194, 194, 255])
        flags = rng.randrange(256) if typ in (0,) or rng.random() < 0.1 else 0
        if typ == 0:
            value = rng.randbytes(8) + struct.pack(">I", rng.choice([50, 51, 52, 53, 54, 56, 57, 58, 0, 1 << 31])) + self.bytes(40)
        elif typ in (1, 2):
            value = struct.pack(">IIHHI", rng.choice([0, 1, rng.getrandbits(32)]), rng.choice([0, 1499, 1500, 1 << 20]), rng.choice([0, 1, 65535]), rng.choice([0, 1, 65535]), rng.getrandbits(32))
            value += b"".join(self.pad(self.param()) for _ in range(rng.randint(0, 4)))
        elif typ == 3:
            gaps, repeats = rng.randint(0, 3), rng.randint(0, 3)
            value = rng.randbytes(8) + struct.pack(">HH", self.length(gaps), self.length(repeats)) + rng.randbytes(4 * (gaps + repeats))
        elif typ in (4, 5):
            value = self.param() if rng.random() < 0.3 else struct.pack(">HH", 1, 12) + rng.randbytes(8)
        elif typ in (6, 9):
            value = self.causes()
        elif typ == 7:
            value = rng.randbytes(4)
        elif typ in (10, 12, 13, 64, 255):
            value = self.bytes(40)
        elif typ == 130:
            value = b"".join(self.pad(self.param()) for _ in range(rng.choice([1, 1, 2, 2, 0, 3])))
        elif typ == 192:
            value = rng.randbytes(4 + 4 * rng.randint(0, 4))
        elif typ == 194:
            value = rng.randbytes(4 + 8 * rng.randint(0, 3))
        else:
            value = b""
        if rng.random() < 0.03:
            value += self.bytes(5)
        return struct.pack(">BBH", typ, flags, self.length(4 + len(value))) + value

    def packet(self):
        rng = self.rng
        port = lambda: 5000 if rng.random() < 0.95 else rng.choice([0, 1, 65535])
        raw = struct.pack(">HHII", port(), port(), rng.choice([0, rng.getrandbits(32)]), 0)
        raw += b"".join(self.pad(self.chunk()) for _ in range(rng.choice([0, 1, 1, 1, 1, 2, 3, 5])))
        raw = bytearray(raw)
        change = rng.random()
        if change < 0.1:
            del raw[rng.randint(0, len(raw)):]
        elif change < 0.3:
            for _ in range(rng.randint(1, 3)):
                raw[rng.randrange(len(raw))] = rng.choice([0, 1, 4, 255, rng.randrange(256)])
        if len(raw) >= 12 and rng.random() < 0.99:
            raw[8:12] = bytes(4)
            raw[8:12] = struct.pack("<I", crc32c(raw))
        return bytes(raw)


def compare(rust, blood, count, seed):
    import build
    gen = Gen(random.Random(seed))
    path = build.TARGET / "packets.txt"
    inputs = [gen.packet().hex() for _ in range(count)]
    path.write_text("\n".join(inputs) + "\n")
    a, b = (subprocess.run([*p, "packets", path], check=True, capture_output=True, text=True).stdout.splitlines() for p in (rust, blood))
    assert len(a) == len(b) == count, (len(a), len(b), count)
    bad = [i for i in range(count) if a[i] != b[i]]
    for i in bad[:5]:
        print(f"{inputs[i]}\n  rust  {a[i]}\n  blood {b[i]}")
    good = sum("| [" in line for line in a)
    print(f"packets: {count} compared, {good} readable, {len(bad)} differences")
    return len(bad)
