"""Plays Google's and NVIDIA's push services and compares what the Rust and Blood workers make of them."""
import base64
import hashlib
import json
import os
import re
import select
import socket
import ssl
import struct
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PING, ACK, LOGIN, LOGIN_ANSWER, CLOSE, STREAM_ACK, DATA = 0, 1, 2, 3, 4, 7, 8
KEYS = {"private": "ABEiM0RVZneImaq7zN3u_wEjRWeJq83vASNFZ4mrzf8",
        "public": "BLNo8mFD1M54OgvYcExJZ6P0ORT3FshHXeVVn9BKOr7KUM7nlQvkUPOrHa6Mh0wMBMol5NbfELQ7aMRvr4RxW0I",
        "auth": "AAECAwQFBgcICQoLDA0ODw"}


def decode(text):
    return base64.urlsafe_b64decode(text + "=" * (-len(text) % 4))


def encode(data):
    return base64.urlsafe_b64encode(data).decode().rstrip("=")


def varint(value):
    out = b""
    while value >= 0x80:
        out += bytes([value & 0x7F | 0x80])
        value >>= 7
    return out + bytes([value])


def number(field, value):
    return varint(field << 3) + varint(value)


def text(field, value):
    value = value.encode() if isinstance(value, str) else value
    return varint(field << 3 | 2) + varint(len(value)) + value


def frame(tag, payload=b""):
    return bytes([tag]) + varint(len(payload)) + payload


def split_frames(data, versioned):
    """The whole frames in `data` and the rest."""
    found = []
    while True:
        at = 1 if versioned else 0
        size = shift = 0
        at += 1
        while True:
            if at >= len(data):
                return found, data, versioned
            size |= (data[at] & 0x7F) << shift
            shift, at = shift + 7, at + 1
            if data[at - 1] < 0x80:
                break
        if len(data) < at + size:
            return found, data, versioned
        found.append(data[:at + size])
        data, versioned = data[at + size:], False


HELLO = bytes([41])
WELCOME = HELLO + frame(LOGIN_ANSWER, text(1, "login-id"))
CHECKIN = varint(7 << 3 | 1) + struct.pack("<Q", 42) + varint(8 << 3 | 1) + struct.pack("<Q", 2**64 - 7)
ACCEPT = {"/checkin": [(200, CHECKIN)], "/c2dm": [(200, b"token=gcm-token")],
          "/fis/projects/project/installations": [(200, b'{"authToken":{"token":"fis-token"}}')],
          "/fcm/projects/project/registrations": [(200, b'{"token":"fcm-token"}')], "/pns/registrations": [(204, b"")]}


class Message:
    """A message to seal for the keys the client registered. `fields` is what `data` holds."""

    def __init__(self, kind, scheme="aesgcm", identifier="", immediate=False, broken=False, **fields):
        self.plain = json.dumps({"data": {"messageType": json.dumps(kind), **fields}})
        self.scheme, self.identifier, self.immediate, self.broken = scheme, identifier, immediate, broken


class Servers:
    def __init__(self, seal, web, connections, context):
        self.seal, self.connections, self.context = seal, connections, context
        self.web_log, self.log, self.running, self.keys = [], [], True, KEYS
        self.answers = {**ACCEPT, **web}
        # Sealing starts a program, which a slow machine takes long over while the client's steps go on. A saved
        # registration's keys are known, so its messages are sealed before the client starts.
        self.ready = {}
        self.seal_all(connections)
        outer = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_POST(self):
                body = self.rfile.read(int(self.headers["content-length"]))
                outer.web_log.append(outer.described(self.path, self.headers, body))
                served = sum(line.startswith(self.path + " ") for line in outer.web_log)
                plan = outer.answers[self.path]
                status, answer, *wait = plan[min(served, len(plan)) - 1]
                if wait:
                    time.sleep(wait[0])
                if status == 0:
                    time.sleep(answer)
                    self.close_connection = True
                    return
                self.send_response(status)
                if status != 204:
                    self.send_header("content-length", str(len(answer)))
                try:
                    self.end_headers()
                    if status != 204:
                        self.wfile.write(answer)
                except OSError:
                    self.close_connection = True

            def log_message(self, *_):
                pass

        self.http = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.http.daemon_threads = True
        # `localhost` is `::1` first, and Windows takes two seconds to refuse a closed port.
        both = socket.has_dualstack_ipv6()
        self.listener = socket.create_server(("", 0) if both else ("127.0.0.1", 0), family=socket.AF_INET6 if both else socket.AF_INET, dualstack_ipv6=both)
        self.listener.settimeout(0.02)
        self.threads = [threading.Thread(target=self.http.serve_forever, args=(0.02,)), threading.Thread(target=self.accept)]
        for thread in self.threads:
            thread.start()

    def described(self, path, headers, body):
        """A request without what differs between any two runs."""
        kept = {name.lower(): value for name, value in headers.items() if name.lower() not in ("host", "content-length")}
        shown = body.hex()
        if path != "/checkin":
            shown = body.decode()
        if kept.get("content-type") == "application/json":
            value = json.loads(body)
            if "fid" in value:
                assert re.fullmatch("[c-f][A-Za-z0-9_-]{21}", value["fid"]), value
                value["fid"] = "x"
            if "web" in value:
                self.keys = {"public": value["web"]["p256dh"], "auth": value["web"]["auth"]}
                assert len(decode(self.keys["public"])) == 65 and len(decode(self.keys["auth"])) == 16
                value["web"].update(p256dh="x", auth="x")
            shown = json.dumps(value, sort_keys=True)
        shown = shown.replace(f"127.0.0.1:{self.http.server_port}", "HOST")
        return f"{path} {json.dumps(kept, sort_keys=True)} {shown}"

    def accept(self):
        number = 0
        while self.running:
            try:
                stream = self.listener.accept()[0]
            except TimeoutError:
                continue
            stream.settimeout(5)
            number += 1
            self.log.append("connection")
            plan = self.connections[min(number, len(self.connections)) - 1]
            if plan == ["refuse"]:
                stream.close()
                continue
            try:
                # The Rust comparison program speaks without TLS, since its roots are built in.
                if stream.recv(1, socket.MSG_PEEK) == b"\x16":
                    stream = self.context.wrap_socket(stream, server_side=True)
                self.serve(stream, plan)
            except OSError as error:
                self.log.append(f"broken {type(error).__name__}")
            stream.close()

    def serve(self, stream, plan):
        buffered, versioned, count = b"", True, 0

        def read(wait):
            nonlocal buffered, versioned, count
            pending = isinstance(stream, ssl.SSLSocket) and stream.pending()
            if not pending and not select.select([stream], [], [], wait)[0]:
                return True
            try:
                data = stream.recv(65536)
            except ConnectionError:
                data = b""
            found, buffered, versioned = split_frames(buffered + data, versioned)
            for one in found:
                count += 1
                self.log.append(one.hex())
            return bool(data)

        while count == 0:
            if not self.running or not read(0.02):
                return
        self.seal_all([plan])
        for action in plan:
            if isinstance(action, Message):
                action = self.ready[action, self.keys["public"]]
            if isinstance(action, float):
                until = time.monotonic() + action
                while time.monotonic() < until:
                    if not self.running or not read(0.005):
                        return
            elif isinstance(action, int):
                while count < action:
                    if not self.running or not read(0.02):
                        return
            elif action == "leave":
                return
            else:
                stream.sendall(action)
        while self.running and read(0.02):
            pass

    def seal_all(self, plans):
        """Makes the frames of the messages in `plans` that are not sealed for the client's keys yet."""
        messages = [action for plan in plans for action in plan if isinstance(action, Message) and (action, self.keys["public"]) not in self.ready]
        requests = [{**self.keys, "scheme": message.scheme, "plain": message.plain} for message in messages]
        for message, sealed in zip(messages, self.seal(requests) if requests else []):
            self.ready[message, self.keys["public"]] = self.framed(message, *sealed)

    def framed(self, message, body, dh, salt):
        if message.broken:
            body = body[:-1] + bytes([body[-1] ^ 1])
        payload = text(3, "from") + text(5, "category")
        if message.scheme == "aesgcm":
            payload += text(7, text(1, "crypto-key") + text(2, "dh=" + dh)) + text(7, text(1, "encryption") + text(2, "salt=" + salt))
        payload += text(9, message.identifier) if message.identifier else b""
        payload += text(21, body) + (number(24, 1) if message.immediate else b"")
        return frame(DATA, payload)

    def stop(self):
        self.running = False
        self.http.shutdown()
        for thread in self.threads:
            thread.join()
        self.http.server_close()
        self.listener.close()


IDENTITY = {"projectId": "project", "apiKey": "key", "senderId": "123 4", "appId": "app&", "firebaseAppId": "1:1:web:abc", "vapidKey": "vapid"}
CONFIG = {"providerId": "nvidia", "deviceId": "device", "identity": IDENTITY,
          "timing": {"request": 1500, "connect": 1500, "login": 3000, "heartbeat": 600000, "minimumHeartbeat": 200, "maximumHeartbeat": 1680000,
                     "heartbeatAnswer": 400, "collect": 150, "firstRetry": 100, "lastRetry": 400}}
USER = {"user": "user", "provider": "nvidia", "generation": 7}


def saved(config=CONFIG, account="nvidia:user", age=60, **changes):
    """A registration as the Rust core saves it."""
    i = config["identity"]
    parts = [account, config["deviceId"], i["projectId"], i["apiKey"], i["senderId"], i["appId"], i["firebaseAppId"], i["vapidKey"], "PNS", "client"]
    value = {"android_id": 11, "security_token": 12, "gcm_token": "old-gcm", "fcm_token": "old-fcm", "endpoint": "https://e",
             "private_key": list(decode(KEYS["private"])), "public_key": list(decode(KEYS["public"])), "auth_secret": list(decode(KEYS["auth"])),
             "received_persistent_ids": [], "created_at_seconds": int(time.time()) - age, "parts": parts}
    return {**value, **changes}


def timed(**changes):
    return {**CONFIG, "timing": {**CONFIG["timing"], **changes}}


def refused(path, *answers):
    return {path: list(answers) + ACCEPT[path]}


LIBRARY = Message("LIBRARY_CHANGE", changedIds='["a","b"]')
FIS, FCM = "/fis/projects/project/installations", "/fcm/projects/project/registrations"
LOGIN_REFUSED = HELLO + frame(LOGIN_ANSWER, text(3, number(1, 401)))
QUICK_HEARTBEAT = HELLO + frame(LOGIN_ANSWER, text(7, number(3, 1)))

# Each has the web answers, the plans of the connections, what is saved, the configuration and the steps.
SCENARIOS = {
    "a first registration": ({}, [[WELCOME, LIBRARY, 0.4]], None, CONFIG, [600]),
    "the newer encryption": ({}, [[WELCOME, Message("FAVORITES_CHANGE", scheme="aes128gcm", changedIds="[]")]], None, CONFIG, [600]),
    "a saved registration": ({}, [[WELCOME, LIBRARY]], saved(), CONFIG, [500]),
    "an old registration": ({}, [[WELCOME]], saved(age=8 * 24 * 3600), CONFIG, [400]),
    "a registration nearly too old": ({}, [[WELCOME]], saved(age=7 * 24 * 3600 - 60), CONFIG, [300]),
    "a registration for another account": ({}, [[WELCOME]], saved(account="nvidia:other"), CONFIG, [400]),
    "keys that do not belong together": ({}, [[WELCOME]], saved(private_key=[1] * 32), CONFIG, [400]),
    "a registration without a token": ({}, [[WELCOME]], saved(fcm_token=""), CONFIG, [400]),
    "messages heard before": ({}, [[WELCOME]], saved(received_persistent_ids=[f"id-{n}" for n in range(70)]), CONFIG, [300]),
    "a saved text that is no registration": ({}, [[WELCOME]], "{", CONFIG, [400]),
    "a saved registration that lacks a field": ({}, [[WELCOME]], {"android_id": 1}, CONFIG, [400]),
    "a device that Google forgot": (refused("/checkin", (401, b"")), [[WELCOME]], saved(age=8 * 24 * 3600), CONFIG, [600]),
    "a refused check-in": (refused("/checkin", (500, b""), (200, b""), (200, b"\xff"), (200, CHECKIN[:-1])), [[WELCOME]], None, CONFIG, [2000]),
    "a refused device": (refused("/c2dm", (403, b""), (200, b"Error=NO"), (200, b"token=")), [[WELCOME]], None, CONFIG, [1500]),
    "a refused installation": (refused(FIS, (400, b"{}"), (200, b"{"), (200, b'{"authToken":{"token":1}}')), [[WELCOME]], None, CONFIG, [1500]),
    "a refused endpoint": (refused(FCM, (500, b""), (200, b"[]"), (200, b'{"token":""}')), [[WELCOME]], None, CONFIG, [1500]),
    "a refused subscription": (refused("/pns/registrations", (401, b""), (203, b"")), [[WELCOME]], None, CONFIG, [1200]),
    "an answer without end": (refused("/c2dm", (200, b"token=" + b"x" * 65536)), [[WELCOME]], None, CONFIG, [500]),
    "an answer just short enough": (refused("/c2dm", (200, b"token=" + b"x" * 65530)), [[WELCOME]], None, CONFIG, [500]),
    "an answer that never comes": (refused("/c2dm", (0, 1.0)), [[WELCOME]], None, timed(request=300), [1100]),
    "no vapid key and no sender": ({}, [[WELCOME]], None, {**CONFIG, "identity": {**IDENTITY, "senderId": "", "vapidKey": ""}}, [500]),
    "no token for the account": ({}, [[WELCOME]], None, CONFIG, [{"token": False}, 300, {"token": True}, 700]),
    "a refused login": ({}, [[LOGIN_REFUSED], [WELCOME, LIBRARY]], saved(), CONFIG, [900]),
    "a login refused three times": ({}, [[LOGIN_REFUSED], [LOGIN_REFUSED], [LOGIN_REFUSED], [WELCOME, LIBRARY]], saved(), CONFIG, [2500]),
    "a login answer with the error code 0": ({}, [[HELLO + frame(LOGIN_ANSWER, text(3, number(1, 0))), LIBRARY]], saved(), CONFIG, [500]),
    "a ping before the login answer": ({}, [[HELLO + frame(PING), 0.1, frame(LOGIN_ANSWER, text(1, "login-id")), frame(PING)]], saved(), CONFIG, [500]),
    "a login without an answer": ({}, [[HELLO]], saved(), timed(login=300), [550]),
    "an old version of the protocol": ({}, [[bytes([40]) + WELCOME[1:]], [bytes([38]) + WELCOME[1:], LIBRARY]], saved(), CONFIG, [700]),
    "a frame that is too large": ({}, [[WELCOME + bytes([DATA]) + varint(65537)], [WELCOME, LIBRARY]], saved(), CONFIG, [700]),
    "a malformed frame": ({}, [[WELCOME + frame(DATA, b"\x4a\x05a")], [WELCOME + frame(DATA, bytes([0x4B])), 0.1, "leave"], [WELCOME, LIBRARY]], saved(), CONFIG, [1000]),
    "a frame in pieces": ({}, [[WELCOME[:1], 0.05, WELCOME[1:4], 0.05, WELCOME[4:] + frame(PING)[:1], 0.05, frame(PING)[1:]]], saved(), CONFIG, [500]),
    "pings": ({}, [[WELCOME, frame(PING), frame(PING, number(2, 1)), frame(9, b"abc"), frame(PING)]], saved(), CONFIG, [400]),
    "a heartbeat and its answer": ({}, [[QUICK_HEARTBEAT, 2, frame(ACK), 3, frame(ACK, number(2, 1)), "leave"], [WELCOME]], saved(), CONFIG, [800]),
    "a heartbeat without an answer": ({}, [[QUICK_HEARTBEAT], [WELCOME]], saved(), CONFIG, [900]),
    "ten messages": ({}, [[WELCOME] + [Message("LIBRARY_CHANGE", identifier=f"m{n}", changedIds=f'["{n}"]') for n in range(13)]], saved(), CONFIG, [700]),
    "a message to acknowledge at once": ({}, [[WELCOME, Message("SESSION_CHANGE", identifier="m", immediate=True), Message("LIBRARY_CHANGE", immediate=True)]],
                                         saved(), CONFIG, [500]),
    "several kinds of change": ({}, [[WELCOME, Message("FAVORITES_CHANGE", changedIds='["f"]'), LIBRARY, Message("SUBSCRIPTION_CHANGE"),
                                      Message("PLATFORM_SYNC_CHANGE", platformSyncInfo='{"platformCode":"STEAM","syncState":"SYNCING"}'),
                                      Message("LINKEDACCOUNT_CHANGE", accountLinkedInfo='{"accountType":"STEAM","linked":true}'),
                                      Message("PLATFORM_SYNC_CHANGE", platformSyncInfo='{"syncState":"DONE","syncDate":"2026","syncGameCount":3}'),
                                      Message("LIBRARY_CHANGE", changedIds=json.dumps(["b"] + [str(n) for n in range(90)]))]], saved(), CONFIG, [700]),
    "messages that cannot be read": ({}, [[WELCOME, Message("LIBRARY_CHANGE", broken=True), frame(DATA, text(9, "x")), Message("KV_STORE_CHANGE"),
                                           Message("FAVORITES_CHANGE", scheme="aes128gcm", accountLinkedInfo="{"), LIBRARY]], saved(), CONFIG, [600]),
    "a close by the server": ({}, [[WELCOME, frame(CLOSE)], [WELCOME, LIBRARY]], saved(), CONFIG, [900]),
    "a refused connection": ({}, [["refuse"], ["refuse"], [WELCOME, LIBRARY]], saved(), CONFIG, [1200]),
    "a lost connection": ({}, [[WELCOME, "leave"], ["leave"], ["leave"], [WELCOME, LIBRARY]], saved(), CONFIG, [1500]),
    "signed out during a registration": (refused("/checkin", (200, CHECKIN, 0.4)), [[WELCOME]], None, CONFIG, [150, {"account": None}, 800]),
    # The first change still waits when the account goes, and so is never published.
    "signed out and in again": ({}, [[WELCOME, LIBRARY], [WELCOME, LIBRARY]], saved(), timed(collect=1500), [500, {"account": None}, 700, {"account": USER}, 2500]),
    "another account": ({}, [[WELCOME]], saved(), CONFIG, [200, {"account": {**USER, "user": "other", "generation": 8}}, 700]),
    "a new generation of the same account": ({}, [[WELCOME, 0.4, LIBRARY]], saved(), CONFIG, [200, {"account": {**USER, "generation": 8}}, 700]),
    "another provider": ({}, [[WELCOME]], saved(), CONFIG, [200, {"account": {**USER, "provider": "other"}}, 500]),
    "an account without an id": ({}, [[WELCOME]], saved(), CONFIG, [{"account": {**USER, "user": ""}}, 300]),
    "switched off and on": ({}, [[WELCOME]], saved(), CONFIG, [200, {"config": None}, 500, {"config": CONFIG}, 400]),
    "a new configuration": ({}, [[WELCOME]], saved(), CONFIG, [200, {"config": {**CONFIG, "identity": {**IDENTITY, "vapidKey": "new"}}}, 800]),
    "a change that ends the wait for a retry": (refused("/checkin", (500, b"")), [[WELCOME]], None, timed(firstRetry=5000), [300, {"config": timed(firstRetry=5000)}, 600]),
}


def certificate(run, blood):
    """A TLS context for a throwaway certificate, and the certificate."""
    made = json.loads(run(blood, "push-certificate", {}))
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, "pair.pem")
        with open(path, "w") as file:
            file.write(made["cert"] + made["key"])
        context.load_cert_chain(path)
    return context, made["cert"]


def compare(run_all, rust, blood):
    def run(program, operation, request):
        return run_all(program, [(operation, json.dumps(request))])[0]

    def seal(requests):
        answers = [json.loads(answer) for answer in run_all(rust, [("push-seal", json.dumps(request)) for request in requests])]
        return [(bytes.fromhex(sealed["body"]), sealed["dh"], sealed["salt"]) for sealed in answers]

    context, root = certificate(run, blood)

    failed = False
    for name, (web, connections, stored, config, steps) in SCENARIOS.items():
        results = []
        for program in (rust, blood):
            servers = Servers(seal, web, connections, context)
            url = f"http://127.0.0.1:{servers.http.server_port}"
            record = stored
            if isinstance(stored, dict) and "parts" in stored:
                parts = [f"{url}/pns" if part == "PNS" else part for part in stored["parts"]]
                record = {**stored, "fingerprint": hashlib.sha256("\0".join(["opennow-push-registration", *parts]).encode()).hexdigest()}
                del record["parts"]
            answer = json.loads(run(program, "push-live", {
                "url": url, "port": servers.listener.getsockname()[1], "root": root, "config": config, "account": USER, "steps": steps,
                "saved": record if record is None or isinstance(record, str) else json.dumps(record)}))
            time.sleep(0.05)
            servers.stop()
            # Changes that come within milliseconds of each other are published in the order in which a program looks.
            results.append((sorted(answer["events"], key=json.dumps), left(answer["saved"], record), servers.web_log, servers.log))
        same = results[0] == results[1]
        failed |= not same
        print(f"Push, {name}: {'equal' if same else 'DIFFERENT'} ({len(results[0][0])} events, {len(results[0][2])} requests, {len(results[0][3])} frames)")
        if not same:
            for title, one, other in zip(("events", "saved", "requests", "frames"), *results):
                if one == other:
                    continue
                at = next((n for n, pair in enumerate(zip(one, other)) if pair[0] != pair[1]), min(len(one), len(other))) if isinstance(one, list) else 0
                show = (lambda found: found[at:at + 3] if isinstance(found, list) else found)
                print(f"  {title} from {at}, {len(one)} and {len(other)}\n  rust  {show(one)}\n  blood {show(other)}")
    return failed


def left(texts, before):
    """The saved registrations without what is new in every run."""
    out = {}
    for account, written in texts.items():
        if written.startswith("{") and "created_at_seconds" in written and json.loads(written) != before:
            value = json.loads(written)
            assert len(value["private_key"]) == 32 and len(value["public_key"]) == 65 and len(value["auth_secret"]) == 16, value
            assert re.fullmatch("[0-9a-f]{64}", value["fingerprint"]) and abs(value["created_at_seconds"] - time.time()) < 60, value
            value.update(private_key=0, public_key=0, auth_secret=0, created_at_seconds=0, fingerprint=0)
            value["endpoint"] = re.sub(r"127\.0\.0\.1:\d+", "HOST", value["endpoint"])
            written = json.dumps(value, sort_keys=True)
        out[account] = "as before" if before and written == json.dumps(before) else written
    return out


def config_file(rng):
    """A push.json that is mostly usable."""
    urls = ["https://pns.example/", "https://pns.example", "https://pns.example//", "http://pns.example", "https://", "https://u@h", "https://u:p@h", "https://:p@h",
            "https://h?x", "https://h#x", "https://h:8443/a", "https://h:99999", "nonsense", "HTTPS://H", " https://h ", "https://[::1]", "https://a b", 5, ""]
    values = {"providerIdpId": ["nvidia"] * 8 + ["alliance", " nvidia", ""], "projectId": ["project"] * 8 + ["  ", 1, None], "apiKey": ["key", "key", " key\u00a0"],
              "senderId": ["1", "1", "1", 1], "appId": ["app"], "firebaseAppId": ["1:1:web:a"], "vapidKey": ["vapid", "", " ", 1], "pnsServer": urls[:3] * 6 + urls,
              "pnsVersion": ["v1", "/v2/", "", "v 1", "v1?x", "/", 2], "pnsClientId": ["client"] * 9 + [""], "enabled": [True] * 6 + [False, "true", 1, None]}

    def entry():
        return {name: rng.choice(options) for name, options in values.items()
                if rng.random() < {"enabled": 0.5, "vapidKey": 0.7, "pnsVersion": 0.7}.get(name, 0.98)}
    chance = rng.random()
    value = entry() if chance < 0.7 else [rng.choice([entry(), entry(), 1, None]) for _ in range(rng.randint(0, 4))]
    file = json.dumps(value)
    if chance > 0.95:
        file = rng.choice([None, "", "{", "null", "5", file + " " * 65536, file + "x"])
    return {"file": file, "provider": rng.choice(["nvidia"] * 6 + ["alliance"])}


def message(rng):
    """What a message says, and how it is sealed."""
    twice = lambda value: json.dumps(value) if rng.random() < 0.6 else value
    platform = {"platformCode": rng.choice(["STEAM", 1, None]), "syncState": rng.choice(["DONE", None]), "syncDate": rng.choice(["2026", 5]),
                "syncGameCount": rng.choice([3, 0, -1, 1.0, "3", 2**64 - 1, 2**64, None])}
    data = {"messageType": twice(rng.choice(["LIBRARY_CHANGE", "FAVORITES_CHANGE", "SUBSCRIPTION_CHANGE", "LINKEDACCOUNT_CHANGE", "PLATFORM_SYNC_CHANGE"] * 3
                                            + ["SESSION_CHANGE", "KV_STORE_CHANGE", "library_change", "", 1, None])),
            "changedIds": rng.choice([json.dumps, twice])(rng.choice([["a", "b"], [], ["\u00e9\""], ["a", 1], "a", None, {"a": 1}])),
            "platformSyncInfo": rng.choice([json.dumps, twice, json.dumps])(rng.choice([platform, platform, platform, [], 5, None])),
            "accountLinkedInfo": rng.choice([json.dumps, twice, json.dumps])(rng.choice([{"accountType": "EPIC", "linked": True}, {"linked": "yes"}, {"accountType": 1}, None])),
            "regionIds": "[", "changeIdType": 5}
    data = {name: value for name, value in data.items() if name == "messageType" or rng.random() < 0.5}
    if rng.random() < 0.04:
        data[rng.choice(["platformSyncInfo", "accountLinkedInfo"])] = "{"
    plain = json.dumps(rng.choice([{"data": data}] * 20 + [{"data": [1]}, {}, [], data]))
    if rng.random() < 0.03:
        plain = plain[:-1]
    return {"plain": plain, "scheme": rng.choice(["aesgcm", "aes128gcm"]), "record": rng.choice([4096, 4096, 16384, 200, 33, 18]), "padding": rng.choice([0, 0, 1, 30])}


def opened(rng, request, sealed):
    """How the sealed message reaches the client, sometimes damaged."""
    body, dh, salt = bytes.fromhex(sealed["body"]), "dh=" + sealed["dh"], "salt=" + sealed["salt"]
    legacy = request["scheme"] == "aesgcm"
    encoding = rng.choice([request["scheme"], request["scheme"].upper(), None])
    key, encryption = (rng.choice([dh, f"p256ecdsa=x; {dh}", f"dh=?;{dh}", f" {dh} "]), rng.choice([salt, f"keyid=p256dh;{salt}"])) if legacy else (None, None)
    if not legacy and encoding and rng.random() < 0.3:
        key, encryption = "dh=AQ", "salt=AQ"
    if rng.random() < 0.25:
        damage = rng.randrange(8)
        at = rng.randrange(len(body))
        if damage < 3:
            body = body[:at] + bytes([body[at] ^ 1 << rng.randrange(8)]) + body[at + 1:]
        elif damage == 3:
            body = body[:at]
        elif damage == 4:
            encoding = rng.choice(["br", "", "aesgcm", "aes128gcm"])
        elif damage == 5:
            key = rng.choice([None, "", "dh=", dh + "=", dh[:-4], "DH=" + dh[3:]])
        elif damage == 6:
            encryption = rng.choice([None, "", "salt=AQ", salt + "A"])
        else:
            body += b"\0"
    return {**KEYS, "encoding": encoding, "key": key, "encryption": encryption, "body": body.hex()}


def messages(rng, run_all, rust, blood, count):
    """Compares what both programs read in sealed messages."""
    made = [message(rng) for _ in range(count)]
    sealed = run_all(rust, [("push-seal", json.dumps({**KEYS, **request})) for request in made])
    requests = [("push-open", json.dumps(opened(rng, request, json.loads(answer)))) for request, answer in zip(made, sealed)]
    answers = [run_all(program, requests) for program in (rust, blood)]
    wrong = [case for case in zip(requests, *answers) if case[1] != case[2]]
    read = sum(answer not in ("refused", "nothing") for answer in answers[0])
    print(f"push messages: {count - len(wrong)}/{count} equal, {read} of them readable")
    for (_, request), one, other in wrong[:4]:
        print(f"  {request}\n  rust  {one}\n  blood {other}")
    return bool(wrong)
