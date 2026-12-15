"""Compare short repeated message runs with the PK-33m stock consumer."""
import hashlib
import os
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path("docs/evidence/sx-child-storage").resolve()))
import compare as driver
from compare import m, repeat

ORIGINAL = ("nested", "nested-none", "nested-empty", "nested-sparse", "large")
SHORT = tuple(f"list{i}" for i in range(1, 13))
OTHERS = ("fit5", "fit6", "fit7", "fit8", "empty", "uneven", "wide", "long",
          "split4", "split5", "split8", "after4", "after5", "after8")
CASES = ORIGINAL + SHORT + OTHERS
m.LIVE = [(c, s) for c in CASES for s in m.SOURCES]
m.CELLS = [(c, f"{s}-{op}") for c, s in m.LIVE for op in ("drop", "read")]
m.samples = lambda c: 1001 if c in ("large", "long") else 4001
repeat.FIXTURES = ("large", "long")
repeat.KEYS = [(c, f"{s}-{op}") for c in ("nested", "nested-none")
               for s in m.SOURCES for op in ("drop", "read")]
repeat.KEYS += [(c, "slice-drop") for c in ("list3", "fit7", "fit8", "wide", "split4", "split5")]


def varint(n):
    return bytes([n]) if n < 128 else bytes([128 | (n & 127)]) + varint(n >> 7)


def frame(tag, payload):
    return bytes([tag]) + varint(len(payload)) + payload


def fixtures(root):
    raw = (Path(os.environ["SX_GRPC_DIR"]) / "codec/data/nested.pb").read_bytes()
    if hashlib.sha256(raw).hexdigest() != "b3ef138e55613ea57183355cda2e4e939f2d4c8f61fcfdf5b63db2ddbf1b56dc":
        raise ValueError("unexpected nested.pb")
    prefix, first, second = raw[:47], raw[47:70], raw[70:91]
    # The original has four pairs of child frames, 23 then 21 bytes each.
    kids = []
    for i in range(47, len(raw), 44):
        assert raw[i:i+2] == bytes([34, 21]) and raw[i+23:i+25] == bytes([34, 19])
        kids.extend([raw[i:i+23], raw[i+23:i+44]])
    assert prefix + b"".join(kids) == raw

    def many(n):
        return b"".join((kids * 32)[:n])

    def fixed(n):
        return frame(34, frame(18, b"x" * n))

    values = {f"list{i}": many(i) for i in range(1, 13)}
    for n in range(5, 9):
        values[f"fit{n}"] = first + fixed(21) * (n-1)
    values.update(empty=frame(34, b"") * 12, uneven=second+first*7,
                  wide=many(3)+fixed(126)+many(4), long=many(256))
    for n, extra in ((4, 8), (5, 16), (8, 8)):
        sibling = frame(10, b"z" * 4096)
        # Keep a single name field. Split lists canonicalize to a single run.
        values[f"after{n}"] = many(n) + sibling
        values[f"split{n}"] = many(n) + sibling + many(extra)
    for case in SHORT + OTHERS:
        dest = root / "data" / case
        dest.mkdir(parents=True)
        payload = values[case]
        (dest / "nested.pb").write_bytes((b"" if case.startswith(("after", "split")) else prefix) + payload)
    for case in ("list8", "fit7", "fit8"):
        data = values[case]
        print(case, "estimated slots", 1 + (len(data)-23)//25)


original_invoke = m.invoke


def invoke(root, role, binary, case, mode, n, *prefix):
    if case in ORIGINAL or case == "large-none":
        return original_invoke(root, role, binary, case, mode, n, *prefix)
    exe = root / ("base" if role == "prost" else role) / binary
    cmd = [exe, root / "data" / case, "nested", mode, str(n),
           "prost" if role == "prost" else "pbrs"]
    if prefix:
        out = subprocess.check_output([*prefix, *cmd], text=True)
    else:
        cmd[0] = "counts-probe"
        out = subprocess.check_output(cmd, executable=exe, text=True)
    return list(map(int, out.split()))


m.invoke = repeat.invoke = invoke
if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "fixtures":
        fixtures(Path(sys.argv[2]))
    elif sys.argv[1:] in ([], ["replay"]):
        root = Path(__file__).parent
        m.replay(root)
        repeat.replay(root)
    else:
        driver.main()
