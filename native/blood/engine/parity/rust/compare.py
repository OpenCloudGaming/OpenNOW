"""Compares the two programs' answers line by line. Exits 1 on any difference."""
import collections
import json
import sys

cases, rust, blood = (open(path, encoding="utf-8").read().split("\n") for path in sys.argv[1:4])
if not len(cases) == len(rust) == len(blood):
    sys.exit(f"line counts differ: {len(cases)} {len(rust)} {len(blood)}")
total, different, examples = collections.Counter(), collections.Counter(), {}
for case, want, got in zip(cases, rust, blood):
    if not case:
        continue
    op = json.loads(case)[0]
    total[op] += 1
    if want != got:
        different[op] += 1
        examples.setdefault(op, []).append((case, want, got))
print("cases", sum(total.values()), dict(total))
print("differences", dict(different))
for op, found in examples.items():
    for lines in sorted(found, key=lambda item: len(item[0]))[:4]:
        print(op, *(line[:600] for line in lines), sep="\n   ")
sys.exit(1 if different else 0)
