"""Check integer encoding, merges and the independent link."""
import argparse
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "scalar-merge-20261213"))
import report
from report import measure, tails

measure.CASES.update({f"width{w}": 500_000 for w in range(1, 11)})
measure.CASES["mixed1"] = 15_000
measure.CASES.update({f"encode{w}": 500_000 for w in range(1, 11)})
measure.CASES.update(vary0=500_000, vary1=500_000)


def verify_counters():
    base, trial = (report.load(name + ".json") for name in tails.BUILDS)
    for case in measure.CASES:
        old, new = base[case], trial[case]
        if any(new[k] > old[k] for k in ("calls", "bytes")):
            raise ValueError(f"allocation regression in {case}")
        limit = 0.98 if case in {"encode3", "encode4", "reuse1"} else 1.01
        if new["ir"] > old["ir"] * limit:
            raise ValueError(f"instruction threshold missed in {case}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--export", type=Path, help="create devloop/1 reports from the archived samples")
    group.add_argument("--capture", choices=["base", "trial", "paired", "long", "link"])
    args = parser.parse_args()
    if args.export:
        import devloop

        # The trials were never published. Their tree IDs can be recreated
        # with trials.sh from the base commit and the patches in this folder.
        for directory, revision in [
            (".", "94f3bf19ac23b032223f065a90c0e0c725dd6524"),
            ("ordered", "a3efc12b67f8cc6adccca892b26396da89fbe473"),
        ]:
            devloop.HERE = HERE / directory
            out = args.export / directory
            out.mkdir()
            devloop.export(out, "base", "f12856d45376b6e1ac79e25a8bb8e6f2b8a1d00e")
            devloop.export(out, "trial", revision)
    elif args.capture in tails.BUILDS:
        report.snapshot(args.capture)
    elif args.capture:
        name = args.capture
        if name == "link":
            measure.MODES = {"cpu": 16}
        report.select_run(name)
        measure.capture(Path(name + ".csv"), "trial")
        sys.argv[1:] = [name + "-tails.json.gz", "--capture"]
        tails.main(tuple(measure.CASES), ".time")
    else:
        from summary import compare

        verify_counters()

        measure.MODES = {"cpu": 16}
        meta = report.load("link.json")
        original = report.load("paired.json")
        samples = report.load("link-tails.json.gz")
        if meta["cpu"] != original["cpu"] or samples["cpu"] != meta["cpu"]:
            raise ValueError("expected the same CPU for both links")
        for name in tails.BUILDS:
            binary = name + ".time"
            if (meta["sha256"][binary] == original["sha256"][binary]
                    or samples["sha256"][name] != meta["sha256"][binary]):
                raise ValueError("expected an independent link and matching timings")
        measure.report(Path("link.csv.gz"))
        tails.report(samples, tuple(measure.CASES))
        print("Second link, CPU and wall ratios. Prost/base, Prost/trial, base/trial, Prost drift")
        for case, row in compare(".", "link").items():
            print(f"link   {case:31}", *(f"{a:7.4f} {b:7.4f}" for a, b in row))
        measure.MODES = {"cpu": 16, "alloc": 2, "ir": 2}
        report.verify()
