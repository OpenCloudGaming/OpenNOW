#!/usr/bin/env python3
"""Connects Blood's DTLS to dimpl in both roles, on a clean link and on lossy, reordering ones.

A handshake gives up after a few lost flights, as in Rust. Of 300 at 20% loss, 8 failed with a Blood
client, 4 with a Blood server and 59 between two Rust ends. So a lossy link may time out now and then,
but keys or certificates that differ always fail."""
import concurrent.futures
import pathlib
import subprocess
import sys

here = pathlib.Path(__file__).resolve().parent
root = here.parents[2]
out = here / "out"
out.mkdir(exist_ok=True)
exe = ".exe" if sys.platform == "win32" else ""
subprocess.run(["cargo", "build", "--release", "-q"], cwd=here, check=True)
subprocess.run(["blood", "build", "webrtc.parity.main", "-o", str(out / f"parity{exe}")], cwd=root, check=True)



def compare(case):
    port, blood_role, loss, seed = case
    rust_role = "server" if blood_role == "client" else "client"
    rust = subprocess.Popen(
        [here / f"target/release/webrtc-dtls-parity{exe}", rust_role, str(port), str(port + 1), str(loss), str(seed)],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    blood = subprocess.Popen([out / f"parity{exe}", "dtls", blood_role, str(port + 1), str(port)],
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    rust_text = rust.communicate(timeout=90)[0]
    try:
        blood_text = blood.communicate(timeout=70)[0]
    except subprocess.TimeoutExpired:
        blood.kill()
        blood_text = blood.communicate()[0] + "\nhung"
    r = dict(l.split(" ", 1) for l in rust_text.splitlines() if " " in l)
    b = dict(l.split(" ", 1) for l in blood_text.splitlines() if " " in l)
    good = ("keys" in r and r["keys"] == b.get("keys") and r["local"] == b.get("remote")
            and b["local"] == r.get("remote") and "echoes" in r)
    if loss == 0:
        good = good and r["echoes"] == "200" and "closed" in b
    agree = "keys" not in r or "keys" not in b or r["keys"] == b["keys"]
    timed_out = loss > 0 and agree and "timeout" in rust_text.lower() + blood_text.lower()
    verdict = "ok" if good else "timed out" if timed_out else "FAIL"
    line = f"{verdict:4} blood {blood_role}, loss {loss}%, seed {seed}, profile {r.get('keys', '?')[:1]}"
    return verdict, line if good else f"{line}\n{rust_text}\n---\n{blood_text}"


links = [(0, 1)] + [(20, seed) for seed in range(1, 11)]
cases = [(42000 + 2 * i, role, *link)
         for i, (role, link) in enumerate((r, l) for r in ("client", "server") for l in links)]
with concurrent.futures.ThreadPoolExecutor(8) as pool:
    results = list(pool.map(compare, cases))
print("\n".join(text for _, text in results))
verdicts = [verdict for verdict, _ in results]
sys.exit(1 if "FAIL" in verdicts or verdicts.count("timed out") > 2 else 0)
