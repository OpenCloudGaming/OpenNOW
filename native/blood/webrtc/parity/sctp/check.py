#!/usr/bin/env python3
"""Compares the Blood SCTP stack with the Rust one.

1. `packets`: both describe and rewrite generated, mutated and truncated packets.
2. `replay`: Rust with Rust and Blood with Blood, over the same simulated link with the same tags,
   TSNs and cookies, must send the same packets and report the same events at the same times.
3. `mixed`: Rust with Blood in both roles, with fixed secrets and with the published crate, must
   deliver what each channel promises.
4. `hostile`: as `replay`, with forged packets added whose checksums and tags are good.
"""
import argparse
import random
import signal
import sys

import build
import packets
from link import Endpoint, Link

SIZES = [1, 2, 3, 4, 5, 16, 63, 500, 1099, 1111, 1112, 1113, 1200, 2224, 2225, 5000, 20_000, 65_535, 65_536]


class Scenario:
    """One connection's life, drawn from a seed so that any pair of endpoints can live it."""

    def __init__(self, seed, wrap):
        self.seed, self.wrap = seed, wrap
        rng = random.Random(seed)
        self.quiet = rng.random() < 0.15
        lossy = 0 if self.quiet else rng.choice([0, 0.01, 0.05, 0.2, 0.4])
        self.net = dict(
            loss=lossy,
            repeat=0 if self.quiet else rng.choice([0, 0, 0.05, 0.3]),
            delay=(20, 20) if self.quiet else rng.choice([(1, 1), (20, 20), (5, 60), (1, 300)]),
            corrupt=0 if self.quiet else rng.choice([0, 0, 0, 0.02]))
        self.mtu = rng.choice([1200, 1200, 1200, 576, 1400])
        self.max = rng.choice(["-", 262144, 262144, 65536, 1000])
        self.closing = rng.random() < 0.5
        self.shutdown = rng.random() < 0.3
        self.steps = rng.randint(5, 60)
        self.final = None

    def play(self, sides):
        rng = random.Random(self.seed + 1)
        link = Link(sides, random.Random(self.seed + 2), **self.net)
        self.written = [{}, {}]
        for side in (0, 1):
            tsn = (0xFFFFFFFF - rng.randrange(40)) if self.wrap else rng.randrange(1, 1 << 31)
            cookie = "%064x" % rng.getrandbits(256)
            link.tell(side, f"new {self.mtu} {rng.randrange(1, 1 << 32)} {tsn} {cookie}")
        negotiated = []
        # OpenNOW's own set: one reliable ordered channel and short-lived ones for input.
        for ordered, kind, value in [(1, 0, 0), (0, 2, 5), (1, 2, 10)][:rng.randint(0, 3)]:
            link.tell(0, f"open {ordered} {kind} {value} - {b'input'.hex()} {b'p'.hex() if value else '-'}")
        for _ in range(rng.randint(0, 3)):
            shape = f"{rng.randint(0, 1)} {rng.randint(0, 2)} {rng.choice([0, 1, 3, 50, 65535])}"
            if rng.random() < 0.4:
                sid = rng.choice([x for x in range(20, 40) if x not in negotiated])
                negotiated.append(sid)
                link.tell(0, f"open {shape} {sid} - -")
                link.tell(1, f"open {shape} {sid} - -")
            else:
                link.tell(rng.randint(0, 1), f"open {shape} - {bytes(rng.randrange(97, 123) for _ in range(rng.randint(0, 30))).hex() or '-'} -")
        for side in (1, 0):
            link.do(side, f"init {1 - side} {link.now} {self.max}")
        link.run(rng.choice([0, 100, 3000, 20_000]))
        for n in range(self.steps):
            side = rng.randint(0, 1)
            ids = [0, 1, 2, 4, 3, *negotiated]
            sid = rng.choice(ids[:rng.randint(1, len(ids))])
            what = rng.random()
            if what < 0.75:
                for _ in range(rng.choice([1, 1, 2, 10])):
                    size = rng.choice(SIZES) if rng.random() < 0.6 else rng.randint(1, 40)
                    if rng.random() < 0.02:
                        size = 0 if self.wrap else rng.choice([262_144, 262_145])
                    if size == 0:
                        continue
                    binary = rng.randint(0, 1)
                    for line in link.do(side, f"write {sid} {binary} {size} {rng.randrange(1 << 20)}"):
                        if line.startswith("wrote"):
                            _, length, digest = line.split(" ")
                            self.written[side].setdefault(sid, []).append(f"{binary} {length} {digest}")
            elif what < 0.80:
                link.do(side, f"low {sid} {rng.choice([0, 1000, 60_000])}")
            elif what < 0.84:
                link.tell(side, "hold")
            elif what < 0.92 and self.closing:
                link.do(side, f"closestream {sid}")
            elif what < 0.96 and self.closing:
                shape = f"{rng.randint(0, 1)} {rng.randint(0, 2)} {rng.choice([0, 1, 50])}"
                link.do(side, f"open {shape} - {b'again'.hex()} -")
            link.run(rng.choice([0, 0, 1, 5, 30, 250, 2000]))
        self.shut = self.shutdown and rng.randint(0, 1)
        if self.shutdown:
            link.do(self.shut, "close")
        # After a shutdown both Rust sides repeat themselves for ever; see the fault list in README.md.
        # One side alone does the same once the other has lost the association.
        for _ in range(1 if self.shutdown or self.final else 1000):
            link.run(self.final or 1_000_000)
            if link.lost():
                break
        return link


def problems(scenario, link):
    """What a reader may never see, whoever it talks to."""
    found = []
    shapes = {}
    for side in (0, 1):
        for _, line in link.events[side]:
            w = line.split(" ")
            if w[0] == "open":
                last = w[1]
            elif w[0] == "config":
                shapes.setdefault(int(last), set()).add((w[1] == "1", w[2] == "0"))
    if link.lost() and not scenario.shutdown:
        found.append("the association was lost")
    for side in (0, 1):
        got = {}
        for _, line in link.events[1 - side]:
            if line.startswith("data"):
                _, sid, rest = line.split(" ", 2)
                got.setdefault(int(sid), []).append(rest)
        for sid, sent in scenario.written[side].items():
            received = got.pop(sid, [])
            ordered = all(o for o, _ in shapes[sid])
            reliable = all(r for _, r in shapes[sid])
            complete = reliable and not scenario.closing and not scenario.shutdown
            if ordered:
                rest = iter(sent)
                if not all(m in rest for m in received):
                    found.append(f"stream {sid} from {side} is out of order")
            else:
                pool = list(sent)
                for m in received:
                    if m not in pool:
                        found.append(f"stream {sid} from {side} repeats or invents a message")
                        break
                    pool.remove(m)
            if complete and len(received) != len(sent):
                found.append(f"stream {sid} from {side} delivered {len(received)} of {len(sent)}")
        if any(got.values()):
            found.append(f"data on {list(got)} that nobody sent")
    return found


def has_bad_gap_block(packet):
    """Whether a SACK in the packet has a gap block that starts at its own cumulative TSN."""
    raw, at = bytes.fromhex(packet), 12
    while at + 4 <= len(raw):
        length = int.from_bytes(raw[at + 2:at + 4], "big")
        if raw[at] == 3 and any(raw[i:i + 2] == bytes(2) for i in range(at + 16, at + 16 + 4 * int.from_bytes(raw[at + 12:at + 14], "big"), 4)):
            return True
        at += max(length + 3 & ~3, 4)
    return False


def sent_bad_gap_block(link, side):
    return any(line.startswith("tx ") and has_bad_gap_block(line[3:]) for s, _, answer in link.log if s == side for line in answer)


def lost_to_late_init(link):
    """Whether an INIT that came after the handshake closed an association."""
    for side in (0, 1):
        last = ""
        for s, command, answer in link.log:
            if s != side:
                continue
            if command.startswith("input"):
                last = command.split(" ")[2]
            if "lost" in answer:
                return last[24:26] == "01"
    return False


def play(scenario, pair):
    """The link after the scenario, or none when the endpoints never come to rest."""
    try:
        return scenario.play(pair)
    except RuntimeError as e:
        if "rest" not in str(e):
            raise
        return None


def brief(line):
    return line if len(line) < 200 else f"{line[:120]}... ({len(line)})"


def totals(link):
    return sum(link.sent), sum(line.startswith("data") for side in (0, 1) for _, line in link.events[side])


def replay(rust, blood, seeds, wrap):
    pairs = [[Endpoint(rust), Endpoint(rust)], [Endpoint(blood), Endpoint(blood)]]
    packets_seen = messages = bad = late_inits = 0
    for seed in seeds:
        links = []
        for pair in pairs:
            scenario = Scenario(seed, wrap)
            links.append(scenario.play(pair))
            found = problems(scenario, links[-1])
            if found and lost_to_late_init(links[-1]):
                late_inits += pair is pairs[0]
                found = []
            for text in found:
                print(f"seed {seed} {'rust' if pair is pairs[0] else 'blood'}: {text}")
                bad += 1
        text = differs(*(link.log for link in links))
        if text:
            bad += 1
            print(f"seed {seed}\n{text}")
        n, m = totals(links[0])
        packets_seen, messages = packets_seen + n, messages + m
        if bad > 5:
            break
    print(f"replay: {len(seeds)} connections, {packets_seen} packets, {messages} messages, {bad} differences, {late_inits} lost to a late INIT")
    return bad


def differs(a, b):
    """The first place where two logs part, or none."""
    if a == b:
        return None
    at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
    x, y = (log[at] if at < len(log) else (0, "nothing", []) for log in (a, b))
    lines = [f"  differs at {at}, side {x[0]} after {x[1]}"]
    for i in range(max(len(x[2]), len(y[2]))):
        r, g = (z[2][i] if i < len(z[2]) else "nothing" for z in (x, y))
        if r != g:
            lines.append(f"  line {i} rust  {brief(r)}\n  line {i} blood {brief(g)}")
    return "\n".join(lines[:4])


def stuck(*_):
    raise RuntimeError("endpoint stuck")


def hostile(rust, blood, seeds):
    signal.signal(signal.SIGALRM, stuck)
    packets_seen = lost = bad = died = gaps = 0
    for seed in seeds:
        logs = []
        for program in (rust, blood):
            pair = [Endpoint(program), Endpoint(program)]
            scenario = Scenario(seed, False)
            scenario.net["forged"] = 0.1
            scenario.final = 100_000
            signal.alarm(60)
            try:
                link = scenario.play(pair)
                logs.append(link.log)
            except RuntimeError as e:
                logs.append(str(e))
            signal.alarm(0)
            for side in pair:
                side.process.kill()
                side.process.wait()
        if isinstance(logs[0], str) or isinstance(logs[1], str):
            if isinstance(logs[1], str) or "endpoint" not in logs[0]:
                print(f"seed {seed}: rust {logs[0] if isinstance(logs[0], str) else 'ran'}; blood {logs[1] if isinstance(logs[1], str) else 'ran'}")
                bad += logs[0] != logs[1]
            else:
                died += 1
            continue
        text = differs(*logs)
        if text and any(has_bad_gap_block(word) for word in text.split() if word.startswith("1388")):
            gaps += 1
        elif text:
            print(f"seed {seed}\n{text}")
            bad += 1
        packets_seen += sum(link.sent)
        lost += link.lost()
    print(f"hostile: {len(seeds)} connections, {packets_seen} packets, {lost} closed, {gaps} left at a bad gap block from Rust, {died} where only Rust crashed or got stuck, {bad} differences")
    return bad


def mixed(name, client, server, seeds, wrap, rust_side):
    pair = [Endpoint(client), Endpoint(server)]
    packets_seen = messages = bad = bad_gaps = late_inits = 0
    for seed in seeds:
        scenario = Scenario(seed, wrap)
        link = play(scenario, pair)
        if link is None:
            print(f"{name} seed {seed}: never comes to rest")
            bad += 1
            continue
        if sent_bad_gap_block(link, 1 - rust_side):
            print(f"{name} seed {seed}: Blood sent a bad gap block")
            bad += 1
        found = problems(scenario, link)
        if found and wrap and sent_bad_gap_block(link, rust_side):
            bad_gaps += 1
            found = []
        elif found and lost_to_late_init(link):
            late_inits += 1
            found = []
        for text in found:
            print(f"{name} seed {seed}: {text}")
            bad += 1
        n, m = totals(link)
        packets_seen, messages = packets_seen + n, messages + m
    print(f"{name}{' across 2^32' if wrap else ''}: {len(seeds)} connections, {packets_seen} packets, {messages} messages, {bad} faults"
          f", {late_inits} lost to a late INIT" + (f", {bad_gaps} lost to Rust's bad gap blocks" if wrap else ""))
    return bad


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--count", type=int, default=300, help="connections for each pairing")
    args.add_argument("--packets", type=int, default=100_000)
    args.add_argument("--seed", type=int, default=1)
    args.add_argument("--wrap", action="store_true", help="replay across a TSN wrap, where Rust is known to differ")
    args.add_argument("--only", choices=["packets", "replay", "mixed", "hostile"])
    args.add_argument("--built", action="store_true", help="use what is in target/")
    o = args.parse_args()
    if o.built:
        (fixed, published), blood = build.PROGRAMS, build.BLOOD_PROGRAM
    else:
        (fixed, published), blood = build.rust(), build.blood()
    seeds = range(o.seed, o.seed + o.count)
    bad = 0
    if o.only in (None, "packets"):
        bad += packets.compare(fixed, blood, o.packets, o.seed)
    if o.only in (None, "replay"):
        bad += replay(fixed, blood, seeds, o.wrap)
    if o.only in (None, "mixed"):
        for wrap in (False, True):
            for name, rust in (("fixed", fixed), ("published", published)):
                if wrap and rust is published:
                    continue
                bad += mixed(f"{name} Rust client, Blood server", rust, blood, seeds, wrap, 0)
                bad += mixed(f"Blood client, {name} Rust server", blood, rust, seeds, wrap, 1)
    if o.only in (None, "hostile"):
        bad += hostile(fixed, blood, seeds)
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
