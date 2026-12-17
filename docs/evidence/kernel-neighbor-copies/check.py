"""Verify that the final clone keeps the prior two-generation memory profile."""
from hashlib import sha256
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
PRIOR = HERE.parent / "kernel-dictionary-clones"
sys.path.insert(0, str(PRIOR))
from spread import fixtures, wire


def rows(path):
    return map(json.loads, path.read_text().splitlines())


def main():
    for name in ("spread.jsonl", "copies.jsonl"):
        n = 0
        for (case, tag, vals), old, new in zip(
                fixtures(), rows(PRIOR/name), rows(HERE/name), strict=True):
            if (old["name"] != case or old["wire"] != sha256(wire(tag, vals)).hexdigest()
                    or new != dict(old, base=old["fast"])):
                raise ValueError(f"{name} changed on {case}")
            n += 1
        if n != 669:
            raise ValueError(name)
        print(name, n, "wire and heap records match")
    offsets = (HERE/"reclone.txt").read_bytes()
    if offsets != (PRIOR/"reclone.txt").read_bytes() or len(offsets.splitlines()) != 94:
        raise ValueError("offset or heap records changed")
    print("94 offsets match")


if __name__ == "__main__":
    main()
