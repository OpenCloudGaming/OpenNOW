"""Checks that the installed Flatpak keeps a sign-in in the desktop's keyring. The sign-in is made up.

It needs an unlocked keyring, `secret-tool` and a session bus of its own. Never run it on your own desktop session:

    export FLATPAK_USER_DIR="${FLATPAK_USER_DIR:-$HOME/.local/share/flatpak}"
    HOME=$(mktemp -d) dbus-run-session -- bash -c '
      echo -n test | gnome-keyring-daemon --unlock --components=secrets
      python3 opennow-qt/packaging/verify_flatpak_keyring.py'
"""
import json
from pathlib import Path
import select
import subprocess
import tempfile

from verify_flatpak import APP_ID


USER = "flatpak-check"
TOKEN = "made-up-token"
SESSION = {
    "provider": {"idpId": "idp", "code": "NVIDIA", "displayName": "NVIDIA",
                 "streamingServiceUrl": "https://example.invalid/", "priority": 0},
    "tokens": {"accessToken": TOKEN, "expiresAt": 4102444800000, "authClientId": "client"},
    "user": {"userId": USER, "displayName": "Player", "membershipTier": "free"},
}


def ask_core(data, *methods):
    """Starts the installed core without a network and returns its answer to each method."""
    core = subprocess.Popen(
        ["flatpak", "run", "--user", "--unshare=network", f"--filesystem={data}",
         "--command=opennow-core", APP_ID, "--data-dir", str(data)],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    )
    pending = b""
    answers = []
    try:
        for number, method in enumerate(("core.hello", *methods)):
            params = {"protocolVersion": 6} if method == "core.hello" else {}
            request = {"type": "request", "id": str(number), "method": method, "params": params}
            core.stdin.write(json.dumps(request).encode() + b"\n")
            core.stdin.flush()
            answer = None
            while answer is None:
                while b"\n" not in pending:
                    if not select.select([core.stdout], [], [], 30)[0]:
                        raise TimeoutError(f"The installed core did not answer {method}")
                    chunk = core.stdout.read1(65536)
                    if not chunk:
                        raise ValueError(f"The installed core ended before it answered {method}")
                    pending += chunk
                line, pending = pending.split(b"\n", 1)
                message = json.loads(line)
                answer = message if message.get("id") == str(number) else None
            if answer.get("ok") is not True:
                raise ValueError(f"The installed core refused {method}: {answer}")
            answers.append(answer.get("result"))
        return answers[1:]
    finally:
        core.kill()
        core.communicate(timeout=5)


def saved_secret():
    """What another program of the desktop finds in the keyring."""
    found = subprocess.run(["secret-tool", "lookup", "service", "app.opennow.auth", "username", f"session:{USER}"],
                           capture_output=True, text=True, timeout=30)
    return found.stdout


def verify_keyring():
    with tempfile.TemporaryDirectory(prefix="opennow-flatpak-keyring-") as directory:
        data = Path(directory)
        # The core moves sign-ins from the plain file of an older version into the keyring.
        plain = data / "auth-state.json"
        plain.write_text(json.dumps({"sessions": [SESSION], "activeUserId": USER}))
        ask_core(data, "auth.session.get")
        secret = saved_secret()
        if not secret or json.loads(secret)["tokens"]["accessToken"] != TOKEN:
            raise ValueError("The installed core did not save the sign-in in the keyring")
        kept = [path.name for path in data.rglob("*") if path.is_file() and TOKEN.encode() in path.read_bytes()]
        if kept:
            raise ValueError(f"The installed core left the sign-in in plain files: {kept}")
        session, = ask_core(data, "auth.session.get")
        if USER not in json.dumps(session):
            raise ValueError(f"The installed core did not read the sign-in from the keyring: {session}")
        # Signing out ends the session the core has read, so it has to read it first, as the application does.
        ask_core(data, "auth.session.get", "auth.logout")
        if saved_secret():
            raise ValueError("The installed core left the sign-in in the keyring after signing out")


if __name__ == "__main__":
    verify_keyring()
    print("Installed Flatpak keyring checks passed")
