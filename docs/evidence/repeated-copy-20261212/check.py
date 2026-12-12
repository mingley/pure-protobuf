"""Verify counterbalanced trials and list instruction or allocation regressions."""
import json

from compare import CASES, HERE, PEERS, verify


def read(name):
    return json.loads((HERE / f"{name}.json").read_text())


def check(data, before):
    rows = verify(data, PEERS)
    original = verify(before, ("base",))
    if data["cpu"] != before["cpu"] or not before["binaries"].items() <= data["binaries"].items():
        raise ValueError("baseline machine or binaries changed")
    losses = set()
    for op, n in CASES:
        _, ir, count, size = rows[op, n, "base"]
        _, old_ir, old_count, old_size = original[op, n, "base"]
        if (count, size) != (old_count, old_size) or abs(ir - old_ir) > 1:
            raise ValueError(f"{op} {n}: baseline drift")
        _, current, allocated, requested = rows[op, n, "candidate"]
        if current > ir * 1.01 or allocated > count * 1.01 or requested > size * 1.01:
            losses.add((op, n))
        if (op, n) in (("copy", 64), ("copy", 256), ("roundtrip", 64), ("tags", 64)):
            if current > ir * 0.98 and allocated > count * 0.98:
                raise ValueError(f"{op} {n}: missing target benefit")
    return losses


if __name__ == "__main__":
    before = read("before")
    for name in ("bulk", "inline", "samples"):
        losses = check(read(name), before)
        print(name, "over 1%:", sorted(losses))
        expected = set() if name == "samples" else {("copy", 0), ("copy", 1)}
        if losses != expected:
            raise ValueError("unexpected regression set")
