#!/usr/bin/env python3
"""Checks that the Rust and Blood builds share one desktop credential store.

usage: keyring_compare.py RUST_PROGRAM BLOOD_PROGRAM [ROUNDS] [SEED]

Run it inside a private session bus with an unlocked keyring, never the person's own:

    HOME=$(mktemp -d) dbus-run-session -- bash -c '
      echo -n test | gnome-keyring-daemon --unlock --components=secrets
      python3 keyring_compare.py RUST_PROGRAM BLOOD_PROGRAM'
"""
import json, os, random, subprocess, sys, tempfile

RUST, BLOOD = sys.argv[1:3]
ROUNDS = int(sys.argv[3]) if len(sys.argv) > 3 else 40
rng = random.Random(int(sys.argv[4]) if len(sys.argv) > 4 else 1)
SERVICE = "app.opennow.push"
failures = checks = 0


def ask(program, mode, **request):
    done = subprocess.run([program, mode], input=json.dumps(request) + "\n", capture_output=True, text=True, timeout=30)
    if done.returncode != 0:
        raise SystemExit(f"{program} {mode} failed on {request['op']}: {done.stderr}")
    return done.stdout.rstrip("\n")


def store(program, op, account, **more):
    return ask(program, "keyring", op=op, service=more.pop("service", SERVICE), account=account, **more)


def expect(label, got, wanted):
    global failures, checks
    checks += 1
    if got != wanted:
        failures += 1
        print(f"DIFFERENT {label}: {got[:600]!r} instead of {wanted[:600]!r}")


def tool(*args, **kwargs):
    return subprocess.run(["secret-tool", *args], capture_output=True, text=True, **kwargs)


def attributes(account):
    """The label and attributes of the items for `account`, as the store shows them.

    GNOME Keyring adds a schema to a few items at random, whichever build saves them, so that is left out.
    """
    shown = tool("search", "--all", "username", account)
    lines = (shown.stdout + shown.stderr).splitlines()
    return "\n".join(sorted(l for l in lines if l.startswith(("label = ", "attribute."))))


def text():
    size = rng.choice([0, 1, 15, 16, 17, 31, 32, 33, 200, 2600, 70000])
    return "".join(rng.choice(["a", "Z", "9", '"', "\\", "\n", "é", "漢", "🎮", "\0"]) for _ in range(size))


for n in range(ROUNDS):
    account = f"registration:{n}-{rng.choice(['plain', 'é漢🎮', 'a b=c;d', 'x' * 300])}"
    first, second = text(), text()
    for writer, reader in ((RUST, BLOOD), (BLOOD, RUST)):
        name = "Rust to Blood" if writer == RUST else "Blood to Rust"
        expect(f"{name} missing", store(reader, "get", account), "ok null")
        expect(f"{name} save", store(writer, "set", account, secret=first), "ok null")
        created = attributes(account)
        expect(f"{name} load", json.dumps(json.loads(store(reader, "get", account)[3:])), json.dumps(first))
        expect(f"{name} replace", store(reader, "set", account, secret=second), "ok null")
        expect(f"{name} reload", json.dumps(json.loads(store(writer, "get", account)[3:])), json.dumps(second))
        expect(f"{name} still one item", str(attributes(account).count("attribute.username")), "1")
        expect(f"{name} delete", store(reader, "delete", account), "ok null")
        expect(f"{name} deleted", store(writer, "get", account), "ok null")
        expect(f"{name} delete again", store(reader, "delete", account), "ok null")
        if writer == RUST:
            rust_item = created
        else:
            expect("item as shown by the store", created, rust_item)
            expect("item has its attributes", str(created.count("attribute.")), "4")

# Items from old versions, which set no target, and more than one match.
tool("store", "--label=old", "service", SERVICE, "username", "old", input="from before")
for program in (RUST, BLOOD):
    expect("old item", store(program, "get", "old"), 'ok "from before"')
expect("old item replaced", store(BLOOD, "set", "old", secret="newer"), store(RUST, "set", "old", secret="newer"))
expect("old item kept", str("attribute.target" in attributes("old")), "False")
expect("old item delete", store(BLOOD, "delete", "old"), "ok null")
for extra in ("1", "2"):
    tool("store", "--label=two", "service", SERVICE, "username", "two", "target", "default", "extra", extra, input="twice")
for op in ("get", "set", "delete"):
    expect(f"two matches {op}", store(BLOOD, op, "two", secret="x"), store(RUST, op, "two", secret="x"))
expect("save bytes", store(RUST, "set_bytes", "bytes", secret="fffe"), "ok null")
expect("secret that is not text", store(BLOOD, "get", "bytes"), store(RUST, "get", "bytes"))


def session(user, token):
    return {
        "provider": {"idpId": "idp", "code": "NVIDIA", "displayName": "NVIDIA", "streamingServiceUrl": "https://example.invalid/", "priority": 0},
        "tokens": {"accessToken": token, "refreshToken": "r-" + token, "idToken": None, "expiresAt": 1, "authClientId": "client", "clientToken": None, "clientTokenExpiresAt": None, "clientTokenLifetimeMs": None},
        "user": {"userId": user, "displayName": "Player", "email": None, "avatarUrl": None, "membershipTier": "free"},
    }


def files(root):
    found = {}
    for where, _, names in os.walk(root):
        for name in names:
            path = os.path.join(where, name)
            found[os.path.relpath(path, root)] = (oct(os.stat(path).st_mode), open(path, "rb").read().hex())
    return json.dumps(found, sort_keys=True)


def vault_run(program, user, steps, prepare):
    """The answers and files of `steps` on a fresh data directory after `prepare` has filled the store."""
    with tempfile.TemporaryDirectory() as directory:
        prepare()
        out = [ask(program, "vault", op=op, dir=directory, user=user, session=session(user, "new")) for op in steps]
        return "\n".join(out + [files(directory), attributes(f"session:{user}")]).replace(directory, "DIR")


def saved(user, value):
    def prepare():
        store(RUST, "delete", f"session:{user}", service="app.opennow.auth")
        if value is not None:
            store(RUST, "set", f"session:{user}", service="app.opennow.auth", secret=value)
    return prepare


for name, value in (("no session", None), ("a session", json.dumps(session("u", "old"))), ("damaged text", "{"), ("another user", json.dumps(session("v", "old")))):
    for steps in (["load"], ["load", "load", "list"], ["save", "load", "state", "list"], ["remove", "load"], ["active", "set_active", "active"], ["remove_all", "list"]):
        prepare = saved("u", value)
        expect(f"vault with {name}: {' '.join(steps)}", vault_run(BLOOD, "u", steps, prepare), vault_run(RUST, "u", steps, prepare))

# A locked store must fail at once instead of asking.
saved("u", json.dumps(session("u", "old")))()
subprocess.run(["gdbus", "call", "--session", "--dest", "org.freedesktop.secrets", "--object-path", "/org/freedesktop/secrets",
                "--method", "org.freedesktop.Secret.Service.Lock", "['/org/freedesktop/secrets/aliases/default']"], check=True, capture_output=True)
for steps in (["load"], ["save", "load", "state"], ["remove"], ["remove_all"]):
    expect(f"vault with a locked store: {' '.join(steps)}", vault_run(BLOOD, "u", steps, lambda: None), vault_run(RUST, "u", steps, lambda: None))

for op in ("get", "set", "delete"):
    expect(f"{op} when nobody can unlock", store(BLOOD, op, "session:u", service="app.opennow.auth", secret="x"), store(RUST, op, "session:u", service="app.opennow.auth", secret="x"))

print(f"{checks} checks, {failures} different")
sys.exit(failures != 0)
