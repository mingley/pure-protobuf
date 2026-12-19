"""Verify the generated-message comparisons from the repository root."""
import csv
from pathlib import Path
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent


def run(*args):
    return subprocess.check_output([sys.executable, "-B", *args])


def verify(folder):
    tables = []
    checked = {}
    for suite in ("packed", "shuffled"):
        data = folder / (suite + ".csv")
        tables.append(run("bench/tables.py", suite, data, "--blocks", "8", "--cases"))
        with data.open() as stream:
            for row in csv.DictReader(stream):
                key = row["case"], row["operation"]
                assert key[0].startswith(suite + "_")
                checked.setdefault(key, {})
    assert len(checked) == 72 and b"".join(tables) == (folder / "cases.md").read_bytes()
    with (folder / "counts.csv").open() as stream:
        for row in csv.DictReader(stream):
            samples = checked[row["case"], row["operation"]]
            role = row["backend"]
            assert role not in samples and row["iterations"] == "1024"
            samples[role] = row
    for samples in checked.values():
        assert set(samples) == {"candidate", "before", "prost"}
        for k in ("checksum", "wire_fnv1a64"):
            assert len({x[k] for x in samples.values()}) == 1
        for k in ("allocation_calls", "requested_bytes"):
            assert samples["candidate"][k] == samples["before"][k]
    assert run(HERE.parent / "view/visits.py", folder) == (folder / "visits.md").read_bytes()
    assert run(HERE / "controls.py", folder) == (folder / "controls.md").read_bytes()
    print("All 72 cases, allocation checks, repeat traversals and width controls matched.")


def losses(folder):
    blocks = {}
    for suite in ("packed", "shuffled"):
        with (folder / (suite + ".csv")).open() as stream:
            for row in csv.DictReader(stream):
                case = blocks.setdefault((row["case"], row["operation"]), {})
                group = case.setdefault(row["pair"], {})
                assert row["backend"] not in group
                group[row["backend"]] = int(row["cpu_ns"]) / int(row["iterations"])
    assert len(blocks) == 72 and all(len(pairs) == 8 for pairs in blocks.values())
    for peer in ("before", "prost"):
        columns = []
        for operation in ("parse_owned", "read_all", "round_trip"):
            medians = [median(row[peer] / row["pbrs"] for row in pairs.values())
                       for (_, op), pairs in blocks.items() if op == operation]
            assert len(medians) == 24
            columns.append(sum(value < 1 for value in medians))
        yield tuple(columns)


if __name__ == "__main__":
    verify(HERE)
    verify(HERE / "tail")
    verify(HERE / "groups")
    verify(HERE / "groups" / "single")
    verify(HERE.parent / "first")
    verify(HERE.parent / "first" / "shared")
    assert list(losses(HERE.parent / "first")) == [(11, 4, 13), (3, 10, 3)]
    assert list(losses(HERE.parent / "first/shared")) == [(8, 8, 14), (3, 10, 3)]
    layout = HERE / "layout"
    assert run(HERE / "controls.py", layout) == (layout / "controls.md").read_bytes()
    with (layout / "offsets.csv").open() as stream:
        offsets = list(csv.DictReader(stream))
    assert len(offsets) == 8 and len({r["loop_sha256"] for r in offsets}) == 1
    assert all(int(r["function_hex"], 16) + int(r["offset_hex"], 16) == int(r["loop_hex"], 16)
               and int(r["loop_hex"], 16) % 64 == int(r["mod_64"]) for r in offsets)
    assert [int(r["mod_64"]) for r in offsets] == [35, 51, 51, 35, 51, 51, 51, 51]
    print("The separate layout replay table and recorded offsets matched.")
