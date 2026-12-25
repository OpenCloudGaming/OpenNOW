#!/usr/bin/env python3
"""Asks two opennow-core programs the same questions on this Mac and compares the replies.

usage: compare_core.py RUST_PROGRAM BLOOD_PROGRAM. native/blood/parity/core.py asks far more, but only on Linux."""
import json, os, subprocess, sys, tempfile

REQUESTS = [
    ("core.hello", {"protocolVersion": 6, "shell": "qt", "shellVersion": "0.5.4"}),
    ("settings.get", {}),
    ("settings.set", {"key": "fps", "value": 120}),
    ("settings.set", {"key": "maxBitrateMbps", "value": 1e9}),
    ("settings.set", {"key": "nope", "value": 1}),
    ("settings.get", {}),
    ("settings.reset", {}),
    ("no.such.method", {}),
]


def lines():
    return [json.dumps({"type": "request", "id": str(number), "method": method, "params": params})
            for number, (method, params) in enumerate(REQUESTS, 1)]


def replies(program):
    with tempfile.TemporaryDirectory() as home:
        process = subprocess.Popen([program], env={"HOME": home, "PATH": os.environ["PATH"]}, text=True,
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        answers = []
        for number, line in enumerate(lines(), 1):
            process.stdin.write(line + "\n")
            process.stdin.flush()
            for reply in process.stdout:
                answer = json.loads(reply.replace(home, "HOME"))
                if answer.get("id") == str(number):
                    answers.append(answer)
                    break
        process.stdin.close()
        return answers, process.wait(60)


if __name__ == "__main__":
    rust, blood = (replies(os.path.abspath(program)) for program in sys.argv[1:3])
    for (method, _), ours, theirs in zip(REQUESTS, rust[0], blood[0]):
        print(f"{method}: {'equal' if ours == theirs else f'differs{chr(10)}  rust  {json.dumps(ours)[:3000]}{chr(10)}  blood {json.dumps(theirs)[:3000]}'}")
    print(f"exit codes: {rust[1]} {blood[1]}, replies: {len(rust[0])} {len(blood[0])} of {len(REQUESTS)}")
    sys.exit(rust != blood or len(rust[0]) != len(REQUESTS))
