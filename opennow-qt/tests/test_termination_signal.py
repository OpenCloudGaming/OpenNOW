import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time


def children(pid):
    listed = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,stat="], check=True, capture_output=True, text=True)
    rows = [line.split() for line in listed.stdout.splitlines()]
    return [int(row[0]) for row in rows if int(row[1]) == pid and not row[2].startswith("Z")]


def running(pid):
    return subprocess.run(["ps", "-p", str(pid)], stdout=subprocess.DEVNULL).returncode == 0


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
            assert not [pid for pid in started if running(pid)], "the core is still running"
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
