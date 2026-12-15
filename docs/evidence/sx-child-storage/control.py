"""Compare stock generated defaults against the explicit defaults used in both layouts."""
import json
from pathlib import Path
import sys

from compare import m


def collect(root):
    with (root / "stock.jsonl").open("x") as out:
        for case, op in m.LIVE + m.CELLS:
            live = op in m.SOURCES
            row = m.invoke(root, "stock", "count", case, op + "-live" if live else op,
                           1 if live else 4)
            print(json.dumps([case, op, *row]), file=out)


def replay(root):
    lines = (root / "stock.jsonl").read_text().splitlines()
    rows = m.profiles(root)
    for key, line in zip(m.LIVE + m.CELLS, lines, strict=True):
        case, op, *values = json.loads(line)
        if (case, op) != key:
            raise ValueError(line)
        v = rows[key]["base"]
        if op in m.SOURCES:
            ok = m.numbers(values, 4) == v
        else:
            ok = m.numbers(values, 3) == [4*v[0], 4*v[1], 4]
        if not ok:
            raise ValueError((line, v))
    print(len(lines), "stock allocation and retention measurements match explicit defaults")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "run":
        collect(Path(sys.argv[2]))
        replay(Path(sys.argv[2]))
    elif len(sys.argv) < 3:
        replay(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent)
    else:
        raise SystemExit("control.py [RESULTS] or control.py run RESULTS")
