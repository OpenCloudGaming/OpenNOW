#!/usr/bin/env python3
"""Checks that a program outlives a reader that goes away, as Rust programs do. On Unix, writing to a
closed pipe ends a program that does not ignore SIGPIPE.

usage: closed_pipe.py CORE [HELPER...]

CORE must finish the requests it still gets. Each HELPER is started without arguments, which it
refuses on standard error, and must end with its own exit code.
"""
import json, os, pathlib, subprocess, sys, tempfile, time


def without_reader():
    """The writing end of a pipe that nobody reads."""
    reading, writing = os.pipe()
    os.close(reading)
    return writing


def check_core(program):
    with tempfile.TemporaryDirectory() as home:
        data = os.path.join(home, "data")
        core = subprocess.Popen([program, "--data-dir", data], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)

        def request(number, method, params):
            core.stdin.write(json.dumps({"type": "request", "id": str(number), "method": method, "params": params}).encode() + b"\n")
            core.stdin.flush()

        request(1, "core.hello", {"protocolVersion": 6})
        if not json.loads(core.stdout.readline())["ok"]:
            return "refused the shell"
        core.stdout.close()
        request(2, "app.status", {})
        # The reason is printed once the failed write is over, so the next request arrives after it.
        reason = core.stderr.readline()
        if b"output failed" not in reason:
            return f"said {reason!r} and ended with {core.wait()}"
        request(3, "settings.set", {"key": "fps", "value": 90})
        # No answer can arrive, so watch the file. Both builds may drop a request that still runs at the exit.
        settings, deadline = pathlib.Path(data, "settings.json"), time.monotonic() + 20
        while not (settings.exists() and b'"fps": 90' in settings.read_bytes()):
            if core.poll() is not None or time.monotonic() > deadline:
                core.kill()
                return "lost the change that came after the pipe closed"
            time.sleep(0.02)
        core.stdin.close()
        ended = core.wait(20)
        return None if ended == 0 else f"ended with {ended}"


def check_helper(program):
    closed = without_reader()
    ended = subprocess.run([program], stdin=subprocess.DEVNULL, stdout=closed, stderr=closed).returncode
    os.close(closed)
    return None if ended > 0 else f"ended with {ended}"


failed = False
for index, program in enumerate(map(os.path.abspath, sys.argv[1:])):
    problem = (check_helper if index else check_core)(program)
    print(f"{os.path.basename(program)}: {problem or 'ok'}")
    failed |= problem is not None
sys.exit(failed)
