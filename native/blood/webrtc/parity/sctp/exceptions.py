"""Names the places where Blood is meant to differ from Rust. Each rule needs the evidence of its own situation."""
DATA, INIT, INIT_ACK, SACK, SHUTDOWN, FORWARD_TSN = 0, 1, 2, 3, 7, 192
DCEP, EMPTY = 50, (56, 57)
RETRANSMITS, LIFETIME = 1, 2
LATE_INIT, LIMIT, EXPIRED, FRAGMENTS, EMPTY_MESSAGE = NAMES = (
    "late INIT", "retransmission limit", "expired message", "fragment of a message given up", "empty message")


def chunks(packet):
    """`(type, flags, value)` of each chunk of a packet in hex."""
    raw, at = bytes.fromhex(packet), 12
    while at + 4 <= len(raw):
        length = int.from_bytes(raw[at + 2:at + 4], "big")
        yield raw[at], raw[at + 1], raw[at + 4:at + length]
        at += max(length + 3 & ~3, 4)


def word(raw, at, size=4):
    return int.from_bytes(raw[at:at + size], "big")


def after(a, b):
    """Whether TSN `a` comes after `b`."""
    return 0 < (a - b & 0xFFFFFFFF) < 1 << 31


def packets_in(answer):
    return [line[3:] for line in answer if line.startswith("tx ")]


class Sent:
    """What one answer sends: the TSNs of its DATA chunks, and how far its FORWARD-TSN goes."""

    def __init__(self, answer):
        self.data, self.forward, self.init_acks = {}, None, 0
        for packet in packets_in(answer):
            for kind, flags, value in chunks(packet):
                self.init_acks += kind == INIT_ACK
                if kind == DATA and len(value) >= 12:
                    self.data[word(value, 0)] = (word(value, 4, 2), word(value, 8), flags, len(value) - 12)
                elif kind == FORWARD_TSN:
                    self.forward = word(value, 0)


def room(answer):
    """What is left of the buffer, which ends the answer to every `poll`."""
    return int(answer[-1].split(" ")[-1])


class Sender:
    """What is known of one endpoint from its commands and answers."""

    def __init__(self, only_certain=False):
        """`only_certain` leaves out limits that a channel may have but did not report."""
        self.only_certain = only_certain
        self.now, self.shapes, self.chunks, self.passed = 0, {}, {}, None
        self.shutting_down = False
        self.reopened, self.closed, self.unsent_opens = {}, set(), []
        self.empties = 0
        self.inits = 0

    def feed(self, command, answer):
        w = command.split(" ")
        if w[0] in ("input", "timeout"):
            self.now = int(w[1])
        if w[0] == "input":
            for kind, _, value in chunks(w[2]):
                self.inits += kind == INIT
                self.shutting_down |= kind == SHUTDOWN
                if kind == SACK and len(value) >= 4:
                    self.pass_over(word(value, 0))
                elif kind == DATA:
                    self.reopen(value)
        elif w[0] == "write" and w[3] == "0" and answer != ["notopen"]:
            self.empties += 1
        elif w[0] == "open" and w[4] == "-":
            self.unsent_opens.append((int(w[2]), int(w[3])))
        elif w[0] == "close":
            self.shutting_down = True
        elif w[0] == "poll":
            self.inits = 0
            for packet in packets_in(answer):
                for kind, _, value in chunks(packet):
                    if kind == DATA and self.reopen(value) and self.unsent_opens:
                        self.unsent_opens.pop(0)
            sent = Sent(answer)
            for tsn, chunk in sent.data.items():
                self.chunks.setdefault(tsn, (*chunk, []))[4].append(self.now)
            if sent.forward is not None:
                self.pass_over(sent.forward)
            for line in answer:
                w = line.split(" ")
                if w[0] == "open":
                    last = int(w[1])
                elif w[0] == "config":
                    self.shapes[last] = int(w[2]), int(w[3])
                elif w[0] == "closed":
                    self.closed.add(int(w[1]))

    def reopen(self, value):
        """An OPEN message sets the limit of a stream before the event does, or when it is open already."""
        if len(value) >= 20 and word(value, 8) == DCEP and value[12] == 3:
            self.reopened[word(value, 4, 2)] = value[13] & 0x7F, word(value, 18, 2)
            return True
        return False

    def pass_over(self, tsn):
        if tsn in self.chunks and (self.passed is None or after(tsn, self.passed)):
            self.passed = tsn

    def limit(self, tsn, kind):
        """The limit of a chunk that was sent on a channel of this kind."""
        if tsn not in self.chunks or self.chunks[tsn][1] == DCEP:
            return None
        sid = self.chunks[tsn][0]
        # A new channel can take a closed stream while a chunk of the old one is still on its way, if a
        # forged answer ended the reset too early.
        heirs = self.unsent_opens if sid in self.closed else []
        possible = [self.shapes.get(sid, (0, 0))]
        if not self.only_certain:
            possible += [self.reopened.get(sid, (0, 0)), *heirs]
        for shape, value in possible:
            if shape == kind:
                return value
        return None

    def expired(self, tsn):
        limit = self.limit(tsn, LIFETIME)
        return limit is not None and (self.now - self.chunks[tsn][4][0]) // 1_000_000 >= limit

    def used_up(self, tsn):
        limit = self.limit(tsn, RETRANSMITS)
        return limit is not None and len(self.chunks[tsn][4]) > limit

    def message(self, tsn):
        """The TSNs of the fragments that were sent of the message `tsn` belongs to."""
        first = last = tsn
        while not self.chunks[first][2] & 2 and first - 1 & 0xFFFFFFFF in self.chunks:
            first = first - 1 & 0xFFFFFFFF
        while not self.chunks[last][2] & 1 and last + 1 & 0xFFFFFFFF in self.chunks:
            last = last + 1 & 0xFFFFFFFF
        return [first + i & 0xFFFFFFFF for i in range((last - first & 0xFFFFFFFF) + 1)]

    def last_one(self, tsn, sends):
        """Whether Rust gives up a chunk that was sent `sends` times, and Blood does not."""
        return self.limit(tsn, RETRANSMITS) == sends > 0 and self.chunks[tsn][2] & 1

    def given_up(self, tsn):
        """Why Blood does not send a chunk again that Rust does, or none."""
        if tsn not in self.chunks:
            return None
        whole = self.message(tsn)
        if any(self.expired(t) for t in whole):
            return EXPIRED
        return FRAGMENTS if self.chunks[tsn][2] & 3 != 3 and any(self.used_up(t) for t in whole) else None


def explain(rust, blood, at):
    """The name of the exception that parts two logs at `at`, or none when they should not have parted."""
    if at >= min(len(rust), len(blood)) or rust[at][:2] != blood[at][:2] or rust[at][1] != "poll":
        return None
    side = rust[at][0]
    s = Sender()
    for who, command, answer in rust[:at]:
        if who == side:
            s.feed(command, answer)
    r, b = rust[at][2], blood[at][2]
    rs, bs = Sent(r), Sent(b)
    if s.inits and (bs.init_acks > rs.init_acks or ("lost" in r and "lost" not in b)):
        return LATE_INIT
    if s.empties:
        extra = [chunk for tsn, chunk in bs.data.items() if chunk not in rs.data.values()]
        # A full buffer shows no room, so it hides for a while what an empty message takes of it.
        if any(ppid in EMPTY and size == 1 for _, ppid, _, size in extra):
            return EMPTY_MESSAGE
        if r[:-1] == b[:-1] and 0 < room(r) - room(b) <= s.empties:
            return EMPTY_MESSAGE
    sends = {t: len(chunk[4]) + (t in rs.data) for t, chunk in s.chunks.items()}
    for tsn in bs.data.keys() - rs.data.keys():
        if tsn in s.chunks and s.last_one(tsn, len(s.chunks[tsn][4])):
            return LIMIT
    for tsn in rs.data.keys() - bs.data.keys():
        why = s.given_up(tsn)
        if why:
            return why
    # What Blood drops may also be fragments that were never sent. Then the next new chunk differs, or
    # so far only the room in the buffer. Only the message that was sent last can have such fragments.
    for tsn, chunk in rs.data.items():
        if bs.data.get(tsn) == chunk:
            s.chunks.setdefault(tsn, (*chunk, [s.now]))
    is_new = any(t not in s.chunks for t in rs.data.keys() | bs.data.keys())
    if is_new or (r[:-1] == b[:-1] and room(b) > room(r)):
        last = next((t for t in s.chunks if t + 1 & 0xFFFFFFFF not in s.chunks and not any(after(u, t) for u in s.chunks)), None)
        why = last is not None and not s.chunks[last][2] & 1 and s.given_up(last)
        if why:
            return why
    # Otherwise only one of them told the peer to move on, over a chunk the other still has.
    if s.passed is None and s.chunks:
        s.passed = next(iter(s.chunks)) - 1 & 0xFFFFFFFF
    for mine, other, is_rust in ((rs.forward, bs.forward, True), (bs.forward, rs.forward, False)):
        if mine is None:
            continue
        reached = other if other is not None and after(other, s.passed) else s.passed
        first = reached + 1 & 0xFFFFFFFF
        if after(mine, reached) and first in s.chunks:
            if not is_rust:
                return s.given_up(first)
            if s.last_one(first, sends.get(first, 1)):
                return LIMIT
    return None


def overstayed(log, side):
    """The chunks an endpoint sent again although their limit was used up. It may while it shuts down."""
    s, found = Sender(only_certain=True), []
    for who, command, answer in log:
        if who != side:
            continue
        w = command.split(" ")
        if command == "poll" and not s.shutting_down:
            found += [t for t in Sent(answer).data if t in s.chunks and (s.expired(t) or s.used_up(t))]
        s.feed(command, answer)
        # Without its stream a chunk is reliable.
        for sid in [w[1]] if w[0] == "closestream" else [x.split(" ")[1] for x in answer if x.startswith("closed")]:
            s.shapes.pop(int(sid), None)
    return found
