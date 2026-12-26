#!/usr/bin/env python3
"""Connects the whole Blood stack to OpenNOW's str0m in both roles, with SDP and without it as NVST does,
on clean links and on lossy, reordering ones. Media, both kinds of data channel, reports, keyframe
requests, a renegotiation and the close go both ways. Rust connected to itself on the same links shows how
much of what is missing at the end is normal; when that fails it is listed but does not fail the run, because
no Blood took part. Argument: seeds per link, 5 when left out."""
import concurrent.futures
import pathlib
import re
import subprocess
import sys
import tempfile

here = pathlib.Path(__file__).resolve().parent
root = here.parents[2]
out = here / "out"
out.mkdir(exist_ok=True)
exe = ".exe" if sys.platform == "win32" else ""
subprocess.run(["cargo", "build", "--release", "--locked", "-q"], cwd=here, check=True)
subprocess.run(["blood", "build", "webrtc.parity.main", "-o", str(out / f"parity{exe}")], cwd=root, check=True)


def finish(process):
    try:
        return process.communicate(timeout=120)[0]
    except subprocess.TimeoutExpired:
        process.kill()
        return process.communicate()[0] + "\nhung"


COUNT = 300
LINE = re.compile(r"(\w+) got (\d+) twice (\d+) bad (\d+) swapped (\d+)")


def judge(text, mode, place, loss):
    """What is wrong with one side's result, and how many video frames never came. Single packets may be
    lost for good on a lossy link: audio, the loose channel, a keyframe request and now and then a report."""
    kinds = {name: tuple(map(int, rest)) for name, *rest in LINE.findall(text)}
    if len(kinds) != 4:
        return ["no result"], 0, False, 0
    wrong = [f"{name} damaged or repeated" for name, (_, twice, bad, _) in kinds.items() if twice or bad]
    audio = COUNT if mode == "sdp" else 0
    if kinds["ordered"] != (COUNT, 0, 0, 0):
        wrong.append("ordered channel")
    if mode == "sdp" and kinds["video"][3]:
        wrong.append("video out of order")
    if loss == 0 and (kinds["video"][0], kinds["audio"][0], kinds["loose"][0]) != (COUNT, audio, COUNT):
        wrong.append("something missing on a clean link")
    state = dict(re.findall(r"(\w+) (\w+)", text.splitlines()[-1]))
    if state["connected"] != "true" or (loss == 0 and state["reported"] != "true"):
        wrong.append("not connected or no report")
    if mode == "sdp" and (state["changed"] != "true" or (loss == 0 and state["keyframes"] != "1")):
        wrong.append("no direction change or keyframe request")
    if place == "second" and state["closed"] != "true":
        wrong.append("not closed")
    return wrong, COUNT - kinds["video"][0], state["reported"] == "true", int(state["took"])


def compare(case):
    """One connection. The Rust program drops the packets of both directions; with Rust on both ends, the first."""
    port, mode, first, second, loss, seed = case
    with tempfile.TemporaryDirectory() as shared:
        def run(kind, place, own, peer, drops):
            args = [mode, place, shared, str(own), str(peer)]
            command = [out / f"parity{exe}", "stack", *args] if kind == "blood" else [
                here / f"target/release/webrtc-stack-parity{exe}", *args, str(loss if drops else 0), str(seed)]
            return subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        a = run(first, "first", port, port + 1, True)
        b = run(second, "second", port + 1, port, first == "blood")
        texts = finish(a), finish(b)
    results = [judge(text, mode, place, loss) for text, place in zip(texts, ("first", "second"))]
    good = not any(wrong for wrong, *_ in results)
    baseline = first == second == "rust"
    line = f"{'ok  ' if good else 'rust' if baseline else 'FAIL'} {mode} {first} to {second}, loss {loss}%, seed {seed}"
    if not good:
        line += "".join(f"\n{kind} {wrong}\n{text}" for kind, (wrong, *_), text in zip((first, second), results, texts))
    seen = [((mode, loss, f"{sender} to {receiver}"), result[1:]) for sender, receiver, result in
               ((second, first, results[0]), (first, second, results[1]))]
    return good, baseline, line, seen


SEEDS = int(sys.argv[1]) if len(sys.argv) > 1 else 5
links = [(0, 1)] + [(loss, seed) for loss in (2, 5, 10) for seed in range(1, SEEDS + 1)]
pairs = [("blood", "rust"), ("rust", "blood"), ("rust", "rust")]
cases = [(43000 + 2 * i, mode, *pair, *link)
         for i, (mode, pair, link) in enumerate((m, p, l) for m in ("sdp", "direct") for p in pairs for l in links)]
with concurrent.futures.ThreadPoolExecutor(8) as pool:
    results = list(pool.map(compare, cases))
totals = {}
for _, _, line, seen in results:
    print(line)
    for key, one in seen:
        totals.setdefault(key, []).append(one)
print("\nvideo that never arrived; median and longest time until all ordered messages did, and how often some never did")
for (mode, loss, way), ones in sorted(totals.items()):
    times = sorted(took for *_, took in ones if took) or [0]
    print(f"{mode:6} {loss:2}% {way:14} {sum(gone for gone, *_ in ones):4} of {COUNT * len(ones)}; "
          f"{times[len(times) // 2]} ms, {times[-1]} ms, {sum(not took for *_, took in ones)} of {len(ones)}")
print(f"{sum(good for good, *_ in results)} of {len(results)} connections match")
sys.exit(0 if all(good or baseline for good, baseline, *_ in results) else 1)
