"""Joins two endpoint processes with a simulated link in virtual time."""
import random
import struct
import subprocess

from packets import crc32c

MS = 1_000_000


class Endpoint:
    def __init__(self, program):
        self.process = subprocess.Popen(program, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1 << 20)

    def ask(self, command):
        self.process.stdin.write(command + "\n")
        self.process.stdin.flush()
        lines = []
        while True:
            line = self.process.stdout.readline()
            if line == ".\n":
                return lines
            if not line:
                raise RuntimeError(f"endpoint died (exit {self.process.wait()}) on: {command[:200]}")
            lines.append(line.rstrip("\n"))

    def stop(self):
        self.process.stdin.close()
        self.process.wait()


def forge(rng, packet):
    """A packet as a hostile peer could send it: slightly wrong, with a good checksum."""
    raw = bytearray.fromhex(packet)
    for _ in range(rng.choice([1, 1, 2, 4])):
        at = rng.randrange(3, len(raw) // 4 or 4) * 4
        if at + 4 > len(raw):
            continue
        what = rng.random()
        if what < 0.4:
            word, = struct.unpack_from(">I", raw, at)
            struct.pack_into(">I", raw, at, word + rng.choice([-1000, -3, -2, -1, 1, 2, 3, 1000, 1 << 31]) & 0xFFFFFFFF)
        elif what < 0.7:
            half = at + rng.choice([0, 2])
            struct.pack_into(">H", raw, half, rng.choice([0, 1, 2, 3, 4, 20, 21, 65535]))
        elif what < 0.8:
            raw[12] = rng.choice([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 14, 64, 130, 192, 194])
        elif what < 0.9:
            raw[13] = rng.randrange(256)
        else:
            raw += raw[12:12 + rng.randrange(0, len(raw) - 8, 4)]
    raw[8:12] = bytes(4)
    raw[8:12] = struct.pack("<I", crc32c(raw))
    return raw.hex()


class Link:
    """Loses, repeats and delays packets as `rng` says. `log` keeps everything either side did."""

    def __init__(self, sides, rng, loss=0.0, repeat=0.0, delay=(20, 20), corrupt=0.0, forged=0.0):
        self.sides, self.rng = sides, rng
        self.loss, self.repeat, self.delay, self.corrupt = loss, repeat, delay, corrupt
        self.forged = forged
        self.now, self.count, self.flight, self.log = 0, 0, [], []
        self.timeouts = [None, None]
        self.events = [[], []]
        self.sent = [0, 0]
        self.drop = None

    def tell(self, side, command):
        answer = self.sides[side].ask(command)
        self.log.append((side, command[:60], answer))
        return answer

    def poll(self, side):
        for line in self.tell(side, "poll"):
            kind, _, rest = line.partition(" ")
            if kind == "tx":
                self.send(side, rest)
            elif kind == "state":
                a, b, flags, available = rest.split(" ")
                times = [int(t) for t in (a, b) if t != "-"]
                self.timeouts[side] = min(times) if times else None
                self.flags = flags
            else:
                self.events[side].append((self.now, line))

    def send(self, side, packet):
        rng = self.rng
        self.sent[side] += 1
        if rng.random() < self.loss or (self.drop and self.drop(side, packet)):
            return
        if rng.random() < self.corrupt:
            at = rng.randrange(len(packet))
            packet = packet[:at] + rng.choice("0123456789abcdef") + packet[at + 1:]
        if self.forged and rng.random() < self.forged:
            self.arrive(side, forge(rng, packet))
        self.arrive(side, packet)

    def arrive(self, side, packet):
        rng = self.rng
        for _ in range(2 if rng.random() < self.repeat else 1):
            self.count += 1
            self.flight.append((self.now + rng.randint(*self.delay) * MS, self.count, 1 - side, packet))

    def step(self, until):
        """Moves to the next packet or timeout, if that is before `until`."""
        due = [t for t in self.timeouts if t is not None]
        if self.flight:
            due.append(min(self.flight)[0])
        if not due or max(min(due), self.now) > until:
            self.now = max(self.now, until)
            return False
        self.now = max(min(due), self.now)
        arrived = sorted(p for p in self.flight if p[0] <= self.now)
        self.flight = [p for p in self.flight if p[0] > self.now]
        touched = set()
        for _, _, side, packet in arrived:
            self.tell(side, f"input {self.now} {packet}")
            touched.add(side)
        for side in (0, 1):
            if side in touched or (self.timeouts[side] is not None and self.timeouts[side] <= self.now):
                self.tell(side, f"timeout {self.now}")
                self.poll(side)
        return True

    def lost(self):
        """Whether either side has lost the association."""
        return any(line == "lost" for side in (0, 1) for _, line in self.events[side])

    def run(self, ms, limit=100_000):
        until = self.now + ms * MS
        while self.step(until):
            limit -= 1
            if limit == 0:
                raise RuntimeError("the endpoints never come to rest")

    def do(self, side, command):
        answer = self.tell(side, command)
        self.tell(side, f"timeout {self.now}")
        self.poll(side)
        return answer
