#!/usr/bin/env python3
"""Compares the Rust and Blood HTTP and WebSocket clients: compare.py RUST_PROGRAM BLOOD_PROGRAM [--system].

Both make the same requests to server.py. Their results and the bytes they sent must match. The order of
headers is ignored, because reqwest's header map shuffles them after a redirect, and so is the order of
requests, because the server logs each connection when it ends.

--system changes the proxy in this machine's own settings, on Windows and macOS, and turns it off afterwards.
It is for a throwaway CI machine. Requests that other programs send through that proxy are ignored."""
import pathlib, subprocess, sys, tempfile, time

here = pathlib.Path(__file__).parent


SYSTEM_HOSTS = ("proxied.test", "skipped.test", "10.1.2.3")


def set_system_proxy(port):
    """Turns the proxy on, or off when `port` is None."""
    if sys.platform == "win32":
        import winreg
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Internet Settings") as key:
            winreg.SetValueEx(key, "ProxyEnable", 0, winreg.REG_DWORD, int(port is not None))
            if port is None:
                return
            winreg.SetValueEx(key, "ProxyServer", 0, winreg.REG_SZ, f"127.0.0.1:{port}")
            winreg.SetValueEx(key, "ProxyOverride", 0, winreg.REG_SZ, "*.skipped.test;10.*;<local>")
    else:
        services = subprocess.run(["networksetup", "-listallnetworkservices"], capture_output=True, text=True, check=True).stdout.splitlines()[1:]
        for service in services:
            for kind in ("-setwebproxy", "-setsecurewebproxy"):
                command = [kind + "state", service.lstrip("*"), "off"] if port is None else [kind, service.lstrip("*"), "127.0.0.1", port]
                subprocess.run(["sudo", "networksetup", *command], check=True)


def run(program, scratch):
    log = scratch / "requests.log"
    log.write_bytes(b"")
    server = subprocess.Popen([sys.executable, "-I", here / "server.py", log], stdout=subprocess.PIPE, text=True)
    try:
        port = server.stdout.readline().strip()
        if system:
            set_system_proxy(port)
        results = subprocess.run([program, "system" if system else f"http://127.0.0.1:{port}"], capture_output=True, text=True, timeout=120)
        time.sleep(1)
    finally:
        if system:
            set_system_proxy(None)
        server.kill()
        server.wait()
    if results.returncode:
        sys.exit(f"{program} failed: {results.stderr}")
    requests = []
    for request in log.read_text().split("\n----\n"):
        if system and not any(host in request for host in SYSTEM_HOSTS):
            continue
        head, _, body = request.partition("\n\n")
        first, *headers = head.splitlines() or [""]
        requests.append("\n".join([first, *sorted(headers), "", body]))
    return results.stdout.replace(port, "PORT").splitlines(), sorted(requests)


system = "--system" in sys.argv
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
if system and not any("proxied.test" in request for request in rust[1]):
    sys.exit("Rust did not use the system proxy, so this proved nothing")
print(f"{len(rust[0])} results and {len(rust[1])} requests compared, {failed} differences")
sys.exit(failed > 0)
