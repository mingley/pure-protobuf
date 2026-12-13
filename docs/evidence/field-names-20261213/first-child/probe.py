"""Run the field placement diagnostic on the renamed schemas and gRPC control messages."""
import csv
import gzip
import json
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
import sys

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE.parents[1] / "scalar-merge-20261213")]
import check
import report

check.CASES = {
    c: 10_000 if c.startswith(("named", "renamed", "both")) else 50_000
    for c in ("named5", "named6", "renamed0", "renamed5", "renamed6",
              "otherrenamed5", "otherrenamed6", "bothrenamed5", "bothrenamed6",
              "empty0", "client1", "server1", "workers2")
}

BASE = "d22c80ed41d3afa06b07144b5b35465398d30c81"
TRIAL = BASE + "+naming.rs@678ff3247dbeebea61b60e8291e77dfd2542aa4a"


def table():
    """Show paired median ranges over both link layouts and window lengths."""
    results = {c: [] for c in check.CASES}
    for link in check.LINKS:
        for run in ("short", "long"):
            with gzip.open(HERE / link / (run + ".csv.gz"), "rt") as f:
                cells = {(r["case"], r["peer"], r["variant"], int(r["block"])): r
                         for r in csv.DictReader(f) if r["mode"] == "cpu"}
            for case in results:
                def paired(p, v, q, w, field="cpu_ns"):
                    return median(int(cells[case, p, v, i][field]) / int(cells[case, q, w, i][field])
                                  for i in range(16))
                results[case].append((
                    100 * (paired("pbrs", "new", "pbrs", "base") - 1),
                    100 * (paired("pbrs", "new", "pbrs", "base", "wall_ns") - 1),
                    paired("prost", "base", "pbrs", "base"),
                    paired("prost", "new", "pbrs", "new"),
                ))
    for case, rows in results.items():
        def change(metric):
            values = []
            for link in check.LINKS:
                pair = [json.loads((HERE / link / (tag + ".json")).read_text())[case][metric]
                        for tag in ("base", "trial")]
                values.append(pair)
            if values[0] != values[1]:
                raise ValueError((case, metric, "layouts differ"))
            return " → ".join(f"{v:g}" for v in values[0])
        columns = [f"`{case}`", change("ir"), change("calls")]
        for i, values in enumerate(zip(*rows)):
            fmt = "{:+.1f} to {:+.1f}" if i < 2 else "{:.2f}–{:.2f}"
            columns.append(fmt.format(min(values), max(values)))
        print("| " + " | ".join(columns) + " |")


def export(out):
    """Export the recorded Linux host only, using the original short windows."""
    import devloop

    check.replay(HERE)
    check.configure("short")
    out.mkdir()
    layout = json.loads((HERE / "layout.json").read_text())
    for ext in ("proto", "prost.rs"):
        if layout["sources"]["base." + ext] != layout["sources"]["trial." + ext]:
            raise ValueError("inputs or Prost module changed")
    for link in check.LINKS:
        folder = HERE / link
        target = out / link
        target.mkdir()
        with gzip.open(folder / "short.csv.gz", "rt") as stream:
            samples = {(r["case"], r["variant"], r["mode"], int(r["block"])): r
                       for r in csv.DictReader(stream) if r["peer"] == "pbrs"}
        for name, revision in (("base", BASE), ("trial", TRIAL)):
            snap = json.loads((folder / (name + ".json")).read_text())
            if snap["sha256"] != {f"{name}.{m}": layout["sha256"][f"{link}/{name}.{m}"]
                                  for m in ("alloc", "time")}:
                raise ValueError("snapshot executable mismatch")
            variant = "base" if name == "base" else "new"
            for case in check.CASES:
                a = samples[case, variant, "alloc", 0]
                ir = [int(samples[case, variant, "ir", i]["ir"]) for i in (0, 1)]
                if snap[case] != dict(calls=int(a["calls"]) / 2000, bytes=int(a["bytes"]) / 2000,
                                      ir=(ir[1] - ir[0]) / 500):
                    raise ValueError((link, name, case, "snapshot differs from repeat"))
            with TemporaryDirectory() as tmp:
                devloop.HERE = Path(tmp)
                (devloop.HERE / "paired.csv.gz").symlink_to(folder / "short.csv.gz")
                (devloop.HERE / (name + ".json")).symlink_to(folder / (name + ".json"))
                devloop.SKIP = dict(status="not_run", data=dict(reason="no syscall or lock capture"))
                devloop.export(target, name, revision)
            report_path = target / (name + ".json")
            data = report_path.read_text().replace("codec.pbrs.merge.", "codec.pbrs.first_child.")
            report_path.write_text(data)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--snapshot"]:
        if sys.argv[2:] not in (["base"], ["trial"]):
            raise SystemExit("choose base or trial")
        report.measure.CASES = check.CASES
        report.snapshot(sys.argv[2])
    elif sys.argv[1:2] == ["--export"]:
        export(Path(sys.argv[2]))
    elif not sys.argv[1:]:
        check.replay(HERE)
        table()
    else:
        check.main()
