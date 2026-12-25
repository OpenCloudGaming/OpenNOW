#!/usr/bin/env python3
"""Shows the faults of README.md on Rust, and what Blood does in the same place."""
import random

import build
from link import MS, Endpoint, Link

RELIABLE, RETRANSMITS, LIFETIME = 0, 1, 2


running = []


def start(program):
    running.append(Endpoint(program))
    return running[-1]


def connect(program, kind, value, tsn=1000, ordered=1, reader=None):
    """A client and a server with channel 20 open, over a link that takes 20 ms."""
    link = Link([start(program), start(reader or program)], random.Random(1))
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
    return f"{len(received(link))} of 6 messages, association {'lost' if link.lost() else 'kept'}"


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


def retransmits(program):
    """How often a message is sent when every packet is lost."""
    out = []
    for limit in (0, 1, 2, 5):
        link = connect(program, RETRANSMITS, limit)
        link.drop = lambda side, _: side == 0
        before = len(link.log)
        write(link, 40)
        link.run(600_000)
        sent = sum(line.startswith("tx ") and line[27:29] == "00" for _, _, answer in link.log[before:] for line in answer)
        out.append(f"limit {limit}: {sent - 1}")
    return ", ".join(out)


def available(program):
    link = connect(program, RELIABLE, 0)
    link.tell(0, "write 20 1 262144 1")
    return link.tell(0, "available")[0]


def empty(program, reader=None):
    link = connect(program, RELIABLE, 0, reader=reader)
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


def late_init(program):
    """The client's own INIT, once more when the connection is up."""
    link = connect(program, RELIABLE, 0)
    init = next(line[3:] for side, _, answer in link.log for line in answer if side == 0 and line.startswith("tx"))
    link.do(1, f"input {link.now} {init}")
    write(link, 40)
    link.run(60_000)
    return f"association {'lost' if link.lost() else 'kept'}, {len(received(link))} of 1 messages"


def restarted(program, client=None):
    """The client is replaced by one that knows nothing, then writes."""
    link = connect(client or program, RELIABLE, 0, reader=program)
    link.sides[0] = start(client or program)
    link.tell(0, f"new 1200 99 5 {'%064x' % 3}")
    link.tell(0, "open 1 0 0 20 - -")
    link.do(0, f"init 1 {link.now} 262144")
    link.run(1000)
    seen = [line for _, line in link.events[1] if line in ("lost", "restarted") or line.startswith("closed 20")]
    if any(line.startswith("closed 20") for line in seen):
        link.tell(1, "open 1 0 0 20 - -")
        link.do(1, f"timeout {link.now}")
    if any(line.startswith("open") for _, line in link.events[0]):
        write(link, 40)
    link.run(60_000)
    return f"{', '.join(seen) or 'nothing seen'}; {len(received(link))} of 1 messages from the new client"


def main():
    blood = build.BLOOD_PROGRAM
    for probe in (lost_at_wrap, expired, fragments, retransmits, available, empty, closed, late_init, restarted):
        # Only the copy with fixed secrets can start next to a TSN wrap.
        rust = build.PROGRAMS[0 if probe is lost_at_wrap else 1]
        print(f"{probe.__name__}\n  rust:  {probe(rust)}\n  blood: {probe(blood)}")
        if probe is empty:
            print(f"  rust to blood: {empty(rust, blood)}\n  blood to rust: {empty(blood, rust)}")
        if probe is restarted:
            print(f"  rust client, blood server: {restarted(blood, rust)}")
        while running:
            running.pop().stop()


if __name__ == "__main__":
    main()
