"""Checks what window_session.py saw on a Mac. Usage: check_window.py SEEN.json ERRORS.log"""
import json
import re
import sys

seen = json.load(open(sys.argv[1]))
log = open(sys.argv[2]).read()
problems = []


def expect(what, got, wanted):
    print(f"{'ok' if got == wanted else 'WRONG'}: {what}: {got}")
    if got != wanted:
        problems.append(what)


for what in ("the picture fills its place", "the window is on the main thread", "it moved", "it is gone", "it is back", "both sockets paused", "both sockets resumed",
             "it plays on", "gone after the session"):
    expect(what, seen.get(what), True)
expect("exit code", seen["exit code"], 0)

# Without a hardware decoder, as on hosted Intel Macs, OpenH264 decodes, and then the window takes no input, as in Rust.
if "External macOS stream window ready (native keyboard/mouse capture: true)" in log:
    KINDS = {"03": "down", "04": "up", "05": "at", "08": "press", "09": "release", "0a": "wheel"}

    def short(message):
        kind = KINDS[message[32:34]]
        return kind if kind in ("at", "wheel") else f"{kind} {message[42:44] if kind in ('down', 'up') else message[40:42]}"

    for what, wanted in {
        "the A key": ["down 41", "up 41"],
        "Shift and F5": ["down a0", "down 74", "up 74", "up a0"],
        "Escape": ["down 1b", "up 1b"],
        "Ctrl and G, which is the shell's": ["down a2", "up a2"],
        "the right button": ["press 03", "release 03"],
        "the wheel": ["wheel"],
        "the mouse in the middle": ["at"],
        "a button while it is locked": ["press 01", "release 01"],
        "the mouse once it is free": ["at"],
    }.items():
        expect(what, [short(message) for message in seen["input"][what]], wanted)
else:
    fell_back = re.search(r"OpenH264/SDL", json.dumps(seen["events"])) is not None
    expect("no hardware decoder, so OpenH264 shows the picture and there is no input to check", fell_back, True)
sys.exit(f"wrong: {', '.join(problems)}" if problems else 0)
