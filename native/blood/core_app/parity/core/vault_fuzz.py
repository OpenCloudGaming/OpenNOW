#!/usr/bin/env python3
"""Runs the same sign-in requests through both builds and compares answers, files and saved secrets.

usage: vault_fuzz.py RUST_PROGRAM BLOOD_PROGRAM WORK_DIR [CASES] [SEED]

On Linux run it inside a private session bus with an unlocked keyring, as keyring_compare.py describes.
On macOS prepare as keyring_items.py describes. Only a session bus can be pointed elsewhere, so the cases
with an unreachable store run on Linux alone. So do those with local files only, the Steam Deck's store.

Each case starts from random, partly damaged files. Afterwards each build also reads what the other left.
"""
import re, base64, hashlib, json, os, random, shutil, subprocess, sys

RUST, BLOOD, WORK = sys.argv[1:4]
CASES = int(sys.argv[4]) if len(sys.argv) > 4 else 300
rng = random.Random(int(sys.argv[5]) if len(sys.argv) > 5 else 1)
DATA = os.path.join(WORK, "data")
SESSIONS, KEYS = "app.opennow.auth", "app.opennow.auth.session-keys"
# Credential Manager takes no longer secret, in either build.
WINDOWS_LIMIT = 2560
USERS = ["u1", "U1", "a/b", "a_b", "é漢", "x y", "9" * 80]


def session(user):
    tokens = {"accessToken": rng.choice(["t", "ü\"\\\n", "k" * 3000]) + str(rng.random()), "expiresAt": rng.choice([0, 1, 2**63, 2**64 - 1]), "authClientId": "client"}
    for name, value in (("refreshToken", "r"), ("idToken", "i"), ("idTokenExpiresAt", 5), ("clientToken", "c"), ("clientTokenExpiresAt", 6), ("clientTokenLifetimeMs", 7)):
        if rng.random() < 0.4:
            tokens[name] = rng.choice([value, None])
    who = {"userId": user, "displayName": rng.choice(["Player", "", "漢"]), "membershipTier": "free"}
    for name in ("email", "avatarUrl"):
        if rng.random() < 0.4:
            who[name] = rng.choice(["a@example.invalid", None])
    provider = {"idpId": rng.choice(["idp", ""]), "code": "NVIDIA", "displayName": rng.choice(["NVIDIA", " "]), "streamingServiceUrl": "https://example.invalid/", "priority": rng.choice([0, -3, 2**62])}
    if rng.random() < 0.1:
        who["extra"] = [1]
    return {"provider": provider, "tokens": tokens, "user": who}


def accounts():
    out = {"activeUserId": rng.choice([None, "", *USERS]), "accounts": []}
    for user in rng.sample(USERS, rng.randint(0, 4)) + rng.choice([[], [""]]):
        entry = {"userId": user, "displayName": "P", "email": None, "avatarUrl": None, "membershipTier": "free", "providerCode": "NVIDIA"}
        for name, value in (("providerName", "N"), ("providerIdpId", "idp"), ("needsSignIn", True)):
            if rng.random() < 0.5:
                entry[name] = value
        out["accounts"].append(entry)
    for name in ("suppressed", "legacyDiscarded"):
        if rng.random() < 0.3:
            out[name] = rng.sample(USERS, rng.randint(0, 2))
    return out


def damage(value):
    """Mostly the value as it is, sometimes with a change that one of the readers might refuse."""
    kind = rng.random()
    if kind < 0.75:
        return json.dumps(value, ensure_ascii=rng.random() < 0.5).encode()
    if kind < 0.9:
        spot = value
        while isinstance(spot, (dict, list)) and spot:
            key = rng.choice(list(spot) if isinstance(spot, dict) else range(len(spot)))
            if not isinstance(spot[key], (dict, list)) or not spot[key] or rng.random() < 0.3:
                if isinstance(spot, dict) and rng.random() < 0.4:
                    del spot[key]
                else:
                    spot[key] = rng.choice([None, 1, -1, 1.5, True, "", "s", [], {}, 2**64])
                break
            spot = spot[key]
        return json.dumps(value).encode()
    text = json.dumps(value).encode()
    cut = rng.randrange(len(text) + 1)
    return rng.choice([text[:cut], text + b" x", text + b"\n ", b"", b"\xff" + text, text.replace(b"a", b"\xc3", 1), b"[]", b"null", b"\xef\xbb\xbf" + text])


def digest(user):
    return hashlib.sha256(user.encode()).hexdigest()


def sanitized(user):
    return "".join(c if (c.isascii() and c.isalnum()) or c in "-_" else "_" for c in user)


def starting_files():
    out = {}
    if rng.random() < 0.7:
        out["accounts.json"] = damage(accounts())
    if rng.random() < 0.4:
        state = {"sessions": [session(rng.choice(USERS + [" "][: rng.random() < 0.05])) for _ in range(rng.randint(0, 3))], "activeUserId": rng.choice([None, *USERS])}
        if rng.random() < 0.3:
            state["session"] = session(rng.choice(USERS))
        out["auth-state.json"] = damage(state)
    if rng.random() < 0.4:
        user = rng.choice(USERS)
        out[f"sessions/{sanitized(rng.choice([user, user, 'other']))}.{rng.choice(['json', 'json', 'txt'])}"] = damage(session(user))
    for user in rng.sample(USERS, rng.choice([0, 0, 1, 2])):
        out[f"fallback-sessions/{digest(user)}.{rng.choice(['json', 'json', 'tmp'])}"] = damage(session(user))
    if rng.random() < 0.1:
        out["fallback-sessions/notes.tmp"] = b"kept"
    if rng.random() < 0.1:
        out[f"secure-sessions/{digest(rng.choice(USERS))}.bin"] = rng.choice([b"", b"x" * 27, b"x" * 28, b"y" * 200])
    if rng.random() < 0.1:
        out[rng.choice(["accounts.json", "auth-state.json", "sessions", "fallback-sessions"]) + "/directory/file"] = b""
    return out


def starting_items():
    out = {}
    for user in rng.sample(USERS, rng.randint(0, 3)):
        try:
            out[(SESSIONS, user)] = damage(session(user)).decode().replace("\0", "")
        except UnicodeDecodeError:
            pass
    if rng.random() < 0.2:
        key = base64.b64encode(bytes(rng.randrange(256) for _ in range(32))).decode()
        out[(KEYS, rng.choice(USERS))] = rng.choice([key, key[:-1], "short", "!" * 44, key.rstrip("=") + "A"])
    if sys.platform == "win32":
        # It also ignores case in names, so "u1" and "U1" share an item. Both stay in the requests.
        one_each = {(service, user.lower()): ((service, user), secret) for (service, user), secret in out.items()}
        out = {name: secret for name, secret in one_each.values() if len(secret.encode("utf-16-le")) <= WINDOWS_LIMIT}
    return out


def write(files):
    shutil.rmtree(DATA, ignore_errors=True)
    os.makedirs(DATA)
    for name in sorted(files, key=len):
        path = os.path.join(DATA, name)
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "wb") as out:
                out.write(files[name])
        except OSError:
            pass


def left(start):
    """Files by name. Encrypted files the builds wrote hold a random nonce, so only their size counts."""
    found = {}
    for where, folders, names in os.walk(DATA):
        for name in names + folders:
            path = os.path.join(where, name)
            state = os.stat(path)
            data = "" if name in folders else open(path, "rb").read()
            relative = os.path.relpath(path, DATA).replace(os.sep, "/")
            sealed = name.endswith(".bin") and data != start.get(relative)
            found[relative] = (oct(state.st_mode), len(data) if sealed else data)
    return found


def run(program, requests, environment):
    done = subprocess.run([program, "vault"], input="".join(json.dumps(r) + "\n" for r in requests), capture_output=True, encoding="utf-8", env=environment, timeout=60)
    if done.returncode != 0:
        raise SystemExit(f"{program} failed: {done.stderr}")
    # "\x85" and the like may appear inside an answer, so split on "\n" alone.
    return done.stdout.split("\n")[:-1]


def comparable(step, answer, created):
    """The part of an answer that both builds must give alike."""
    if step["op"] == "device" and created != "a" * 64 and answer == f'ok "{created}" []':
        return "ok, the new random id in device-identity.json"
    # With two damaged files, the message names whichever the file system lists first; Blood sorts them.
    if step["op"] == "remove_all" and answer.startswith("err "):
        message, warnings = answer[:answer.index(" [")], answer[answer.index(" [") :]
        if "; " not in message.replace("recovered; secure", ""):
            return "err" + warnings
    return without_byte(answer)


def without_byte(answer):
    """Rust adds which byte is wrong."""
    return re.sub(r"(in)?(valid|complete) utf-8 (byte )?sequence (of \d bytes )?from index \d+", "the file is not UTF-8", answer)


def unordered(files):
    """Removing every account lists them in the order the file system gives, which Blood sorts."""
    try:
        found = json.loads(files["accounts.json"][1])
        for name in ("suppressed", "legacyDiscarded"):
            if name in found:
                found[name] = sorted(found[name])
    except (KeyError, TypeError, ValueError):
        return files
    return dict(files, **{"accounts.json": (files["accounts.json"][0], found)})


def keyring_owner():
    """The connection that serves the keyring, which changes when its daemon stops."""
    if sys.platform != "linux":
        return None
    ask = ["dbus-send", "--session", "--print-reply", "--dest=org.freedesktop.DBus", "/", "org.freedesktop.DBus.GetNameOwner", "string:org.freedesktop.secrets"]
    return subprocess.run(ask, capture_output=True, text=True).stdout.split('"')[1:2]


def stored(items, answers):
    """Stops when the keyring did not take the starting items, so that no build is blamed for a lost one."""
    kept = [json.loads(answer[3:]) if answer.startswith("ok ") else answer for answer in answers[len(answers) - len(items) :]]
    if items and kept != list(items.values()):
        raise SystemExit(f"the keyring did not keep the starting items: {answers}")


def item(op, service, user, **more):
    return dict(op=op, service=service, account=f"session:{user}", **more)


different = 0
seen = {}
owner = keyring_owner()
for case in range(CASES):
    files, items = starting_files(), starting_items()
    store = rng.choice(["keyring", "encrypted", "local"])
    if store == "local" and sys.platform != "linux":
        store = "keyring"
    environment = dict(os.environ, PARITY_STORE=store)
    offline = dict(environment, DBUS_SESSION_BUS_ADDRESS="unix:path=/nonexistent")
    steps = []
    for _ in range(rng.randint(1, 6)):
        user = rng.choice(USERS)
        op = rng.choice(["save", "save", "load", "load", "active", "set_active", "sign_in", "remove", "remove_all", "migrate", "migrate", "list", "state", "device"])
        steps.append(dict(op=op, dir=DATA, user=user, session=session(user), legacy="a" * 64))
    unavailable = rng.random() < 0.25 and sys.platform == "linux"
    reads = [dict(op="load", dir=DATA, user=user) for user in USERS] + [dict(op="list", dir=DATA)]
    clear = [item("delete", service, user) for service in (SESSIONS, KEYS) for user in USERS]
    fill = [item("set", service, user, secret=secret) for (service, user), secret in items.items()]
    results = []
    for writer, reader in ((RUST, RUST), (BLOOD, BLOOD), (RUST, BLOOD), (BLOOD, RUST)):
        write(files)
        stored(items, run(RUST, clear + fill + [item("get", service, user) for service, user in items], environment))
        answers = run(writer, steps, offline if unavailable else environment)
        after = left(files)
        identity = after.pop("device-identity.json", None)
        created = json.loads(identity[1])["id"] if identity and identity[1] else None
        answers = [comparable(step, answer, created) for step, answer in zip(steps, answers)]
        kept = run(RUST, [item("get", SESSIONS, user) for user in USERS] + [item("get", KEYS, user) for user in USERS], environment)
        # A key the case did not start with is random, so only its size counts.
        seeded = ["ok " + json.dumps(secret) for (service, _), secret in items.items() if service == KEYS]
        kept = kept[: len(USERS)] + [k if k in seeded else str(len(k)) for k in kept[len(USERS) :]]
        if any(step["op"] == "remove_all" for step in steps):
            after = unordered(after)
        results.append((answers, after, kept, [without_byte(answer) for answer in run(reader, reads, environment)]))
        if keyring_owner() != owner:
            raise SystemExit(f"the keyring daemon stopped in case {case} while {os.path.basename(writer)} and then {os.path.basename(reader)} used it")
    for answer in results[0][0]:
        word = " ".join(answer.split()[:4]) if answer.startswith("err") else "ok"
        seen[word] = seen.get(word, 0) + 1
    for which, result in zip(("Blood", "Rust read by Blood", "Blood read by Rust"), results[1:]):
        if result != results[0]:
            different += 1
            if different <= 8:
                print(f"case {case} ({store}{', no store' if unavailable else ''}): {which} differs; steps {[(s['op'], s['user']) for s in steps]}")
                for part, mine, theirs in zip(("answers", "files", "secrets", "read back"), result, results[0]):
                    if mine != theirs:
                        print(f"  {part}:")
                        pairs = [(k, mine.get(k), theirs.get(k)) for k in sorted({*mine, *theirs})] if part == "files" else zip(range(len(theirs)), mine, theirs)
                        for where, a, b in pairs:
                            if a != b:
                                print(f"    {where}:\n      {str(a)[:1500]}\n      {str(b)[:1500]}")
            break
print(f"{CASES} cases, {different} different; Rust answers: {json.dumps(seen, ensure_ascii=False)}")
sys.exit(different != 0)
