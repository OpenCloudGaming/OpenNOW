"""The video half of the stand-in seat: H.264 pictures in sealed packets with error correction, on a socket of their own.

Built from the formats alone, so that it shares no code with either receiver. Needs ffmpeg and the cryptography package.
"""
import re
import socket
import struct
import subprocess
import threading
import time

from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

KEY = bytes(range(32))
KEY_ID = 7
SSRC = 0x11223344
CODED = 1248  # What one packet holds of a picture.
REPAIR_PERCENT = 20
FPS = 60


def multiply(left, right):
    product = 0
    while right:
        if right & 1:
            product ^= left
        left = (left << 1) ^ (0x11D if left & 0x80 else 0)
        right >>= 1
    return product


TIMES = [bytes(multiply(value, by) for value in range(256)) for by in range(256)]
INVERSE = [0] + [next(other for other in range(1, 256) if TIMES[value][other] == 1) for value in range(1, 256)]


def session_key(label, length):
    """RFC 3711 key derivation."""
    salt = bytearray(KEY_ID.to_bytes(12, "big") + bytes(4))
    salt[7] ^= label
    return Cipher(algorithms.AES(KEY), modes.CTR(bytes(salt))).encryptor().update(bytes(length))


def pictures(count):
    """Annex B access units of a moving test picture, with a keyframe every second."""
    made = subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"testsrc2=size=1920x1080:rate={FPS}", "-frames:v", str(count), "-pix_fmt", "yuv420p", "-c:v", "libx264",
                           "-preset", "ultrafast", "-tune", "zerolatency", "-threads", "1", "-g", str(FPS), "-b:v", "20M", "-x264-params", "aud=1:annexb=1", "-f", "h264", "-"],
                          stdout=subprocess.PIPE, check=True).stdout
    starts = [m.start() for m in re.finditer(rb"\0\0\0\x01\x09", made)] + [len(made)]
    return [made[a + 6:b] for a, b in zip(starts, starts[1:])]


class Video:
    """Sends pictures once the client's first ping has shown where it listens."""

    def __init__(self, host):
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.socket.bind((host, 0))
        self.port = self.socket.getsockname()[1]
        self.pinged = threading.Event()
        self.begin()
        self.cipher, self.salt = AESGCM(session_key(0, 32)), session_key(2, 12)
        threading.Thread(target=self.listen, daemon=True).start()

    def begin(self):
        """Forgets the client of an earlier session."""
        self.client = None
        self.pinged.clear()
        self.sequence, self.stream_index, self.frame = 10, 1, 1

    def listen(self):
        while True:
            _, self.client = self.socket.recvfrom(2048)
            self.pinged.set()

    def seal(self, packet):
        iv = bytearray(12)
        struct.pack_into(">IIH", iv, 2, SSRC, self.sequence >> 16, self.sequence & 0xFFFF)
        iv = bytes(a ^ b for a, b in zip(iv, self.salt))
        return packet[:32] + self.cipher.encrypt(iv, packet[32:], packet[:32])[:-8]

    def packets(self, unit, keyframe):
        """One picture as sealed packets in sending order, each with whether it carries the picture itself."""
        extensions = struct.pack("<HHI", 0x202, 4, len(unit)) + struct.pack("<HHQ", 0x201, 8, self.frame * 1_000_000 // FPS)
        payload = bytes([0x81, 8, 0, 2 if keyframe else 1]) + struct.pack("<II", self.frame * 1_000_000 // FPS, len(extensions)) + extensions + unit
        pieces = [payload[at:at + CODED] for at in range(0, len(payload), CODED)]
        size = max(100, -(-len(pieces) // 4))
        blocks = [pieces[at:at + size] for at in range(0, len(pieces), size)]
        out = []
        for number, block in enumerate(blocks):
            repairs = -(-len(block) * REPAIR_PERCENT // 100)
            where = number << 4 | (len(blocks) - 1) << 6
            plain = []
            for shard in range(len(block) + repairs):
                head = struct.pack(">BBHIIHH", 0x90, 0xE0, self.sequence & 0xFFFF, self.frame * 90_000 // FPS & 0xFFFFFFFF, SSRC, 0x4753, 4)
                correction = struct.pack("<I", REPAIR_PERCENT << 4 | shard << 12 | len(block) << 22)
                if shard < len(block):
                    flags = 1 | (4 if shard == 0 else 0) | (2 if shard == len(block) - 1 else 0)
                    packet = head + struct.pack("<II4B", self.stream_index << 8, self.frame, flags, 0, 0, where) + correction + block[shard].ljust(CODED, b"\0")
                    self.stream_index = self.stream_index + 1 & 0xFFFFFF
                    plain.append(packet)
                else:
                    total = 0
                    for data, source in enumerate(plain):
                        total ^= int.from_bytes(source.translate(TIMES[INVERSE[(repairs + data) ^ (shard - len(block))]]), "big")
                    parity = total.to_bytes(len(plain[0]), "big")
                    packet = head + parity[16:20] + struct.pack("<I", self.frame) + parity[24:27] + bytes([where]) + correction + parity[32:]
                out.append((shard < len(block), self.seal(packet)))
                self.sequence += 1
        self.frame += 1
        return out

    def play(self, units, dropped=lambda picture, packet, count: False, shuffled=False):
        """Sends every picture on time, leaving out the packets `dropped` names."""
        assert self.pinged.wait(10), "the client never pinged the video port"
        began = time.monotonic()
        for number, unit in enumerate(units):
            packets = self.packets(unit, re.search(rb"\0\0\x01[\x25\x45\x65]", unit) is not None)
            kept = [p for at, (_, p) in enumerate(packets) if not dropped(number, at, len(packets))]
            if shuffled:
                kept = [kept[at] for start in range(0, len(kept), 4) for at in reversed(range(start, min(start + 4, len(kept))))]
            time.sleep(max(0, began + number / FPS - time.monotonic()))
            for packet in kept:
                self.socket.sendto(packet, self.client)
