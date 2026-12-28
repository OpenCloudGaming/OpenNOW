#!/usr/bin/env python3
"""Checks that both builds use the same items of the Windows Credential Manager or the macOS keychain.

usage: keyring_items.py RUST_PROGRAM BLOOD_PROGRAM

Every secret here is made up. On macOS make a new, unlocked keychain the default one first, and sign both
programs with the same designated requirement, or the system asks before one may read the other's items.
keyring_compare.py does this for the Secret Service on Linux.
"""
import ctypes, json, subprocess, sys

RUST, BLOOD = sys.argv[1:3]
WINDOWS = sys.platform == "win32"
SERVICE = "app.opennow.parity"
failures = checks = 0


def ask(program, op, account, **more):
    request = json.dumps(dict(op=op, service=SERVICE, account=account, **more)) + "\n"
    try:
        done = subprocess.run([program, "keyring"], input=request.encode(), capture_output=True, timeout=60)
    except subprocess.TimeoutExpired:
        sys.exit(f"{program} {op} hung, probably on a question to the person")
    if done.returncode != 0:
        sys.exit(f"{program} {op} exited with {done.returncode}: {done.stderr.decode(errors='replace')}")
    return done.stdout.decode().rstrip("\r\n")


def expect(label, got, wanted):
    global failures, checks
    checks += 1
    if got != wanted:
        failures += 1
        print(f"DIFFERENT {label}: {str(got)[:400]!r} instead of {str(wanted)[:400]!r}")


def secret_of(answer):
    return json.loads(answer[3:]) if answer.startswith("ok ") else answer


class Credential(ctypes.Structure):
    _fields_ = [("Flags", ctypes.c_uint32), ("Type", ctypes.c_uint32), ("TargetName", ctypes.c_wchar_p), ("Comment", ctypes.c_wchar_p),
                ("LastWritten", ctypes.c_uint64), ("CredentialBlobSize", ctypes.c_uint32), ("CredentialBlob", ctypes.POINTER(ctypes.c_ubyte)),
                ("Persist", ctypes.c_uint32), ("AttributeCount", ctypes.c_uint32), ("Attributes", ctypes.c_void_p),
                ("TargetAlias", ctypes.c_wchar_p), ("UserName", ctypes.c_wchar_p)]


def item(account):
    """The saved item as the system shows it, without its times. On Windows with its secret."""
    if WINDOWS:
        api = ctypes.WinDLL("advapi32", use_last_error=True)
        found = ctypes.POINTER(Credential)()
        if not api.CredReadW(f"{account}.{SERVICE}", 1, 0, ctypes.byref(found)):
            return f"error {ctypes.get_last_error()}"
        c = found.contents
        shown = {name: getattr(c, name) for name in ("Flags", "Type", "TargetName", "Comment", "Persist", "AttributeCount", "TargetAlias", "UserName")}
        shown["secret"] = bytes(c.CredentialBlob[: c.CredentialBlobSize]).hex() if c.CredentialBlobSize else ""
        api.CredFree(found)
        return json.dumps(shown)
    shown = subprocess.run(["security", "find-generic-password", "-s", SERVICE, "-a", account], capture_output=True)
    text = (shown.stdout + shown.stderr).decode(errors="replace")
    return "\n".join(line for line in text.splitlines() if '"cdat"' not in line and '"mdat"' not in line)


accounts = ["session:plain", "session:é漢🎮", "registration:a b=c;d", "session:" + "x" * 300]
secrets = ["", "a", "two words", "é漢🎮", "a\0b", "\0", "\ufeffmark", "line\r\nline\n", json.dumps({"accessToken": "t" * 900})]
if WINDOWS:
    accounts.append("session:" + "x" * 504)
    secrets += ["x" * 1280, "漢" * 1280, "🎮" * 640]
else:
    secrets += ["x" * 2561, "漢" * 70000]
too_long = ["x" * 1281, "漢" * 1281, "🎮" * 640 + "x"] if WINDOWS else []
not_text = ["ff", "00d8", "3dd8", "410042"] if WINDOWS else ["ff", "fffe", "61c3", "eda080"]

for account in accounts:
    ask(RUST, "delete", account)
    for number, secret in enumerate(secrets):
        shown = {}
        for writer, reader in ((RUST, BLOOD), (BLOOD, RUST)):
            name = f"{'Rust to Blood' if writer == RUST else 'Blood to Rust'}, account {account[:24]!r}, secret {secret[:12]!r}*{len(secret)}"
            other = secrets[(number + 1) % len(secrets)]
            expect(f"{name}: missing", ask(reader, "get", account), "ok null")
            expect(f"{name}: save", ask(writer, "set", account, secret=secret), "ok null")
            shown[writer] = item(account)
            expect(f"{name}: read", secret_of(ask(reader, "get", account)), secret)
            expect(f"{name}: replace", ask(reader, "set", account, secret=other), "ok null")
            expect(f"{name}: read back", secret_of(ask(writer, "get", account)), other)
            shown[writer + " replaced"] = item(account)
            expect(f"{name}: delete", ask(reader, "delete", account), "ok null")
            expect(f"{name}: gone", ask(writer, "get", account), "ok null")
            expect(f"{name}: delete what is missing", ask(reader, "delete", account), "ok null")
        expect(f"item for {account[:24]!r}", shown[BLOOD], shown[RUST])
        expect(f"replaced item for {account[:24]!r}", shown[BLOOD + " replaced"], shown[RUST + " replaced"])
        expect("item exists", account in shown[RUST] or not account.isascii(), True)

print("item as the system shows it:", shown[RUST][:900])

account = "session:limits"
for writer, reader in ((RUST, BLOOD), (BLOOD, RUST)):
    expect("save before a refusal", ask(writer, "set", account, secret="kept"), "ok null")
    for secret in too_long:
        expect(f"refusal of {len(secret)} characters", ask(reader, "set", account, secret=secret), "err failed")
        expect("secret after a refusal", secret_of(ask(writer, "get", account)), "kept")
    ask(RUST, "delete", account)
if WINDOWS:
    # Windows itself refuses 513 characters, and both builds refuse more before asking it.
    for size in (505, 506):
        for op in ("get", "set", "delete"):
            long = "session:" + "x" * size
            expect(f"{op} with an account name that is too long", ask(BLOOD, op, long, secret="x"), ask(RUST, op, long, secret="x"))
        expect("save with an account name that is too long", ask(BLOOD, "set", long, secret="x"), "err failed")

for data in not_text:
    expect(f"save bytes {data}", ask(RUST, "set_bytes", account, secret=data), "ok null")
    expect(f"bytes {data} are not text in Rust", ask(RUST, "get", account), "err failed")
    expect(f"bytes {data} are not text in Blood", ask(BLOOD, "get", account), "err failed")
    expect(f"replace bytes {data}", ask(BLOOD, "set", account, secret="text"), "ok null")
    expect(f"replaced bytes {data}", secret_of(ask(RUST, "get", account)), "text")
    expect("save bytes again", ask(RUST, "set_bytes", account, secret=data), "ok null")
    expect(f"delete bytes {data}", ask(BLOOD, "delete", account), "ok null")
    expect(f"deleted bytes {data}", ask(RUST, "get", account), "ok null")

for program in (RUST, BLOOD):
    ask(RUST, "set", "session:u1", secret="lower")
    ask(program, "set", "session:U1", secret="upper")
    expect("names that differ in case", [ask(BLOOD, "get", f"session:{u}1") for u in "uU"], [ask(RUST, "get", f"session:{u}1") for u in "uU"])
    expect("one name deleted", ask(program, "delete", "session:U1"), "ok null")
    expect("the other name", ask(BLOOD, "get", "session:u1"), ask(RUST, "get", "session:u1"))
    ask(RUST, "delete", "session:u1")

print(f"{checks} checks, {failures} different")
sys.exit(failures != 0)
