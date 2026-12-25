#!/usr/bin/env python3
"""Runs the Rust and Blood helpers as root on a Mac and compares what a client sees.

Usage: compare.py INTERFACE RUST_HELPER BLOOD_HELPER   (needs passwordless sudo and no installed helper)

Hosted Macs have no awdl0. There, build both helpers with another interface's name in place of awdl0.
"""
import os
import re
import socket
import subprocess
import sys
import tempfile
import time

SOCKET = "/var/run/opennow-awdl/control.sock"
DIRECTORIES = ["/var/run/opennow-awdl", "/var/db/opennow-awdl"]
JOURNAL = "/var/db/opennow-awdl/restore"


def sudo(*command):
    return subprocess.run(["sudo", "-n", *command], capture_output=True, text=True)


def describe(path):
    return sudo("stat", "-f", "%Su:%Sg %Sp", path).stdout.strip() or "absent"


def interface():
    found = re.search(r"flags=\w+<([^>]*)>", subprocess.run(["ifconfig", INTERFACE], capture_output=True, text=True).stdout)
    return "absent" if not found else "up" if "UP" in found.group(1).split(",") else "down"


def settle(client, frames):
    client.settimeout(5)
    replies = b""
    try:
        client.sendall(frames)
        while len(replies) < len(frames):
            part = client.recv(16)
            if not part:
                return replies.decode() + "|closed"
            replies += part
    except (TimeoutError, ConnectionError) as error:
        return replies.decode() + "|" + type(error).__name__
    return replies.decode()


def connect():
    client = socket.socket(socket.AF_UNIX)
    client.connect(SOCKET)
    return client


class Helper:
    def __init__(self, program):
        self.pid_file = tempfile.mktemp()
        self.process = subprocess.Popen(["sudo", "-n", "sh", "-c", 'echo $$ > "$1"; exec "$2"', "sh", self.pid_file, program])
        for _ in range(100):
            if self.process.poll() is not None:
                break
            try:
                connect().close()
                break
            except OSError:
                time.sleep(0.1)

    def signal(self, name):
        with open(self.pid_file) as file:
            pid = file.read().strip()
        started = time.monotonic()
        sudo("kill", f"-{name}", pid)
        code = self.process.wait(20)
        return code, time.monotonic() - started


def transcript(program):
    seen = []
    note = lambda name, value: seen.append((name, value))
    sudo("rm", "-rf", *DIRECTORIES)
    note("without root", subprocess.run([program], capture_output=True).returncode)
    note("with an argument", sudo(program, "x").returncode)
    note("files after refusals", [describe(path) for path in DIRECTORIES])
    before = interface()
    note("interface before", before)

    helper = Helper(program)
    note("running", helper.process.poll() is None)
    note("directories", [describe(path) for path in DIRECTORIES])
    note("socket", describe(SOCKET))
    note("second copy", sudo(program).returncode)
    first, second = connect(), connect()
    note("first acquires twice", settle(first, b"AA"))
    note("interface while held", interface())
    note("journal while held", describe(JOURNAL))
    note("second acquires", settle(second, b"A"))
    first.close()
    time.sleep(1.5)
    note("interface after first leaves", interface())
    note("second releases", settle(second, b"R"))
    note("interface after release", interface())
    note("journal after release", describe(JOURNAL))
    second.close()
    third = connect()
    note("unknown request", settle(third, b"x"))
    root = sudo("python3", "-c", f"import socket; s = socket.socket(socket.AF_UNIX); s.connect({SOCKET!r}); s.settimeout(5); print(s.recv(1))")
    note("root client", root.stdout.strip() or "refused")
    if before == "up":
        fourth = connect()
        note("lease before a crash", settle(fourth, b"A"))
        helper.signal("KILL")
        note("interface after a crash", interface())
        helper = Helper(program)
        note("interface after a restart", interface())
        note("journal after a restart", describe(JOURNAL))
        fourth.close()
        fifth = connect()
        note("lease before a stop", settle(fifth, b"A"))
    code, seconds = helper.signal("TERM")
    note("exit after SIGTERM", code)
    note("stops within two seconds", seconds < 2)
    note("socket after a stop", describe(SOCKET))
    note("interface after a stop", interface())
    note("journal after a stop", describe(JOURNAL))
    sudo("rm", "-rf", *DIRECTORIES)
    return seen


def main():
    if len(sys.argv) != 4 or os.geteuid() == 0:
        sys.exit(__doc__)
    if os.stat("/dev/console").st_uid != os.getuid():
        print("console user is not us; taking the console for this run")
        sudo("chown", str(os.getuid()), "/dev/console")
    rust, blood = (transcript(os.path.abspath(program)) for program in sys.argv[2:])
    same = rust == blood
    for (name, left), (_, right) in zip(rust, blood):
        print(f"{'same' if left == right else 'DIFFERENT'}  {name}: {left}" + ("" if left == right else f" (Rust) / {right} (Blood)"))
    print("identical" if same else "the helpers differ")
    sys.exit(0 if same else 1)


INTERFACE = sys.argv[1] if len(sys.argv) > 1 else ""
main()
