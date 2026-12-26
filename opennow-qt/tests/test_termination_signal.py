import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time


def children(pid):
    found = []
    for stat in Path("/proc").glob("[0-9]*/stat"):
        try:
            fields = stat.read_text().rsplit(")", 1)[1].split()
        except OSError:
            continue
        if int(fields[1]) == pid and fields[0] != "Z":
            found.append(int(stat.parent.name))
    return found


def wait_until(ready, primary, what):
    deadline = time.monotonic() + 20
    while not ready():
        assert primary.poll() is None, f"the application ended before {what}"
        assert time.monotonic() < deadline, f"no {what}"
        time.sleep(0.05)


def check(binary, situation, number):
    with tempfile.TemporaryDirectory() as directory:
        environment = dict(os.environ, HOME=directory, XDG_DATA_HOME=directory, XDG_CONFIG_HOME=directory,
                           XDG_CACHE_HOME=directory, XDG_RUNTIME_DIR=directory)
        log = Path(directory) / "primary.log"
        fixture = [] if situation == "idle" else [
            "--smoke-test", "--smoke-stream-exit", "--smoke-exit-requested-quit", "--smoke-exit-interactive"]
        with log.open("w") as output:
            primary = subprocess.Popen(
                [binary, "--desktop", "--route", "home" if situation == "idle" else "stream", "--reduced-motion", *fixture],
                env=environment, stdout=output, stderr=subprocess.STDOUT)
        request = None
        started = []
        try:
            if situation == "idle":
                wait_until(lambda: children(primary.pid), primary, "core process")
                time.sleep(2)
                started = children(primary.pid)
            else:
                wait_until(lambda: "SESSION_QUIT_READY" in log.read_text(), primary, "running session")
            if situation == "quit-dialog":
                request = subprocess.Popen([binary, "--request-quit"], env=environment)
                time.sleep(1)
                assert request.poll() is None, "the quit dialog did not open"
            start = time.monotonic()
            primary.send_signal(number)
            code = primary.wait(timeout=8)
            assert code == 0, f"exit code {code}"
            time.sleep(0.2)
            assert not [pid for pid in started if Path(f"/proc/{pid}").exists()], "the core is still running"
            print(f"{situation}: {signal.Signals(number).name} ended it in {time.monotonic() - start:.1f} s")
        finally:
            for process in (request, primary):
                if process and process.poll() is None:
                    process.kill()
                    process.wait()
            print(log.read_text())


if __name__ == "__main__":
    for number in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        check(sys.argv[1], sys.argv[2], number)
