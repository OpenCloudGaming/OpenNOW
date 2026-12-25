#!/usr/bin/env python3
"""Compares the Rust and Blood HTTP and WebSocket clients: compare.py RUST_PROGRAM BLOOD_PROGRAM.

Both make the same requests to server.py. Their results and the bytes they sent must match. The order of
headers is ignored, because reqwest's header map shuffles them after a redirect, and so is the order of
requests, because the server logs each connection when it ends."""
import pathlib, subprocess, sys, tempfile, time

here = pathlib.Path(__file__).parent


def run(program, scratch):
    log = scratch / "requests.log"
    log.write_bytes(b"")
    server = subprocess.Popen([sys.executable, "-I", here / "server.py", log], stdout=subprocess.PIPE, text=True)
    try:
        port = server.stdout.readline().strip()
        results = subprocess.run([program, f"http://127.0.0.1:{port}"], capture_output=True, text=True, timeout=120)
        time.sleep(1)
    finally:
        server.kill()
        server.wait()
    if results.returncode:
        sys.exit(f"{program} failed: {results.stderr}")
    requests = []
    for request in log.read_text().split("\n----\n"):
        head, _, body = request.partition("\n\n")
        first, *headers = head.splitlines() or [""]
        requests.append("\n".join([first, *sorted(headers), "", body]))
    return results.stdout.replace(port, "PORT").splitlines(), sorted(requests)


with tempfile.TemporaryDirectory() as scratch:
    rust, blood = (run(program, pathlib.Path(scratch)) for program in sys.argv[1:3])
failed = 0
for kind, ours, theirs in zip(("result", "request"), rust, blood):
    if len(ours) != len(theirs):
        failed += 1
        print(f"Rust gave {len(ours)} {kind}s and Blood {len(theirs)}")
    for a, b in zip(ours, theirs):
        if a != b:
            failed += 1
            print(f"{kind} differs\n--- Rust\n{a}\n--- Blood\n{b}")
print(f"{len(rust[0])} results and {len(rust[1])} requests compared, {failed} differences")
sys.exit(failed > 0)
