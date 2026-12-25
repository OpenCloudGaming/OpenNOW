#!/usr/bin/env python3
"""Shows the faults listed in README.md on Rust, and what Blood does in the same place."""
import random

import build
from link import MS, Endpoint, Link

RELIABLE, RETRANSMITS, LIFETIME = 0, 1, 2


running = []


def start(program):
    running.append(Endpoint(program))
    return running[-1]


def connect(program, kind, value, tsn=1000, ordered=1):
    """A client and a server with channel 20 open, over a link that takes 20 ms."""
    link = Link([start(program), start(program)], random.Random(1))
    for side in (0, 1):
        link.tell(side, f"new 1200 {side + 7} {tsn} {'%064x' % (side + 1)}")
        link.tell(side, f"open {ordered} {kind} {value} 20 - -")
    for side in (1, 0):
        link.do(side, f"init {1 - side} {link.now} 262144")
    link.run(5000)
    return link


def write(link, *sizes, side=0):
    for size in sizes:
        link.do(side, f"write 20 1 {size} 1")


def received(link, side=1):
    """`(milliseconds, length)` of every message."""
    return [(at // MS, int(line.split(" ")[3])) for at, line in link.events[side] if line.startswith("data")]


def lose(link, *which):
    """Loses the client's next packets with these numbers, counting from zero."""
    seen = [0]

    def drop(side, _):
        seen[0] += side == 0
        return side == 0 and seen[0] - 1 in which
    link.drop = drop


def since(link, began):
    return ", ".join(f"{size} bytes after {at - began} ms" for at, size in received(link)) or "nothing"


def lost_at_wrap(program):
    link = connect(program, RELIABLE, 0, tsn=0xFFFFFFFE)
    lose(link, 0)
    write(link, *[1000] * 6)
    link.run(60_000)
    lost = any(line == "lost" for side in (0, 1) for _, line in link.events[side])
    return f"{len(received(link))} of 6 messages, association {'lost' if lost else 'kept'}"


def expired(program):
    link = connect(program, LIFETIME, 10)
    began = link.now // MS
    lose(link, 0)
    write(link, 40)
    link.run(30)
    write(link, 41)
    link.run(60_000)
    return since(link, began)


def fragments(program):
    link = connect(program, RETRANSMITS, 0)
    began = link.now // MS
    lose(link, 0)
    write(link, 3000)
    link.run(60_000)
    return since(link, began)


def one_retransmit(program):
    link = connect(program, RETRANSMITS, 1)
    began = link.now // MS
    lose(link, 0)
    write(link, 40)
    link.run(60_000)
    return since(link, began)


def available(program):
    link = connect(program, RELIABLE, 0)
    link.tell(0, "write 20 1 262144 1")
    return link.tell(0, "available")[0]


def empty(program):
    link = connect(program, RELIABLE, 0)
    began = link.now // MS
    write(link, 10, 0, 11)
    link.run(600_000)
    return since(link, began)


def closed(program):
    link = connect(program, RELIABLE, 0)
    for _ in range(20):
        link.tell(0, "write 20 1 10000 1")
    link.do(0, "close")
    link.run(60_000)
    return f"{len(received(link))} of 20 messages"


def restarted(program):
    link = connect(program, RELIABLE, 0)
    other = start(program)
    other.ask("new 1200 99 5 " + "%064x" % 3)
    other.ask(f"init 1 {link.now} 262144")
    init = next(line[3:] for line in other.ask("poll") if line.startswith("tx"))
    out = []
    for _ in range(2):
        link.do(1, f"input {link.now} {init}")
        out.append("lost" if any(line == "lost" for _, line in link.events[1]) else "kept")
    return f"association {out[0]} after the first INIT, {out[1]} after the second"


def main():
    for probe in (lost_at_wrap, expired, fragments, one_retransmit, available, empty, closed, restarted):
        # Only the copy with fixed secrets can start next to a TSN wrap.
        rust = build.PROGRAMS[0 if probe is lost_at_wrap else 1]
        print(f"{probe.__name__}\n  rust:  {probe(rust)}\n  blood: {probe(build.BLOOD_PROGRAM)}")
        while running:
            running.pop().stop()


if __name__ == "__main__":
    main()
