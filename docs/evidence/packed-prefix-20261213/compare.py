"""Replay four suites and the same-binary latency checks. Use --capture after building."""
import argparse
import os
from pathlib import Path
import subprocess
import sys

evidence = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(evidence / "packed-nine-20261213"))
from summary import load, summarize
import tails

cases = ("readnine", "readsix", "readlarge", "readrange", "readfront", "readback")


def measure_switch(path, capture, repeat):
    sys.path.insert(0, str(evidence / "packed-wide-reads-20261211"))
    from measure_reads import compare_peers, measure

    measure.CASES = {case + "256": 12000 if repeat else 3000 for case in cases}
    if repeat:
        measure.MODES = {"cpu": 16}
    if capture:
        measure.capture(path, "trial")
    measure.report(path)
    compare_peers(path)


def run(args):
    if args.screen:
        print("=== Follow-up with the precomputed loop bound (prefix.patch + limit.patch) ===")
    else:
        print("=== Initial prefix trial (prefix.patch) ===")
    suites = {
        "switch": ([__file__, "--switch"], ["--capture"], ["--long"]),
        "controls": ([evidence / "packed-wide-reads-20261211/measure_reads.py"], ["--capture", "trial"], ["--long"]),
        "segments": ([evidence / "packed-segments-20261212/segments.py"], ["--capture", "trial"], ["--long"]),
        "groups": ([evidence / "packed-runs-20261213/screen.py"], ["--capture"], ["--repeat"]),
    }
    if args.screen:
        suites = {"switch": suites["switch"]}
    ext = ".csv" if args.capture else ".csv.gz"
    for suite, (command, capture, repeat) in suites.items():
        print("===", suite, "===", flush=True)
        for name in ("paired", "long"):
            bind = ["taskset", "-c", os.environ["REPEAT_CPU"]] if args.capture and name == "long" else []

            def execute(cmd):
                subprocess.run([*bind, sys.executable, "-B", *cmd], cwd=suite, check=True)

            if suite == "switch":
                execute([__file__, "--tails", name + "-tails.json.gz", *(capture if args.capture else [])])
            execute([*command, name + ext, *(capture if args.capture else []), *(repeat if name == "long" else [])])

        first, second = (load(Path(suite, run + ".json")) for run in ("paired", "long"))
        if first["sha256"] != second["sha256"] or first["cpu"] == second["cpu"]:
            raise ValueError(f"expected the same binaries on two CPUs in {suite}")
        if suite == "switch":
            for name, profile in (("paired", first), ("long", second)):
                timed = load(Path(suite, name + "-tails.json.gz"))
                if timed["cpu"] != profile["cpu"] or any(
                    timed["sha256"][v] != profile["sha256"][v + ".time"] for v in tails.BUILDS
                ):
                    raise ValueError(f"latency binary or CPU mismatch in {name}")

    costs = load("cost.json")
    counts = load("separate.json")
    for variant in tails.BUILDS:
        sha = costs[variant]["sha256"]
        if sha != counts["sha256"][variant + ".time"]:
            raise ValueError("inconsistent Callgrind binaries")
        if not args.screen and sha != load("controls/paired.json")["sha256"][variant + ".time"]:
            raise ValueError("profile and timed binaries differ")
        for case in counts.keys() - {"sha256"}:
            trace = counts[case][variant]
            profile = costs[variant][case]
            if (trace["instructions_in_window"], trace["nine_run_calls"]) != (profile["total"], profile["calls"]):
                raise ValueError(f"inconsistent profiles for {variant} {case}")
    if costs["trial"]["readnine"]["calls"] != 1000 or not costs["trial"]["readnine"]["inside_helper"]:
        raise ValueError("could not attribute the nine-byte prefix calls")
    print("Control driver, mean simulated instructions per read in a 1,000-read window")
    for case in sorted(costs["base"].keys() - {"sha256"}):
        current, trial = (costs[v][case] for v in tails.BUILDS)
        delta = (trial["total"] - current["total"]) / 1000
        inside = trial["inside_helper"] / 1000
        print(f"{case:12} change {delta:8g}  trial helper {inside:7g}  outside {delta-inside:8g}")

    summarize(("switch",))
    if not args.screen:
        summarize(("controls", "segments"))
        summarize(("groups",))


if __name__ == "__main__":
    if sys.argv[1:2] == ["--tails"]:
        del sys.argv[1]
        tails.main(cases, ".time")
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--switch", type=Path, help=argparse.SUPPRESS)
        parser.add_argument("--long", action="store_true", help=argparse.SUPPRESS)
        parser.add_argument("--capture", action="store_true")
        parser.add_argument("--screen", action="store_true", help="only the six width and order checks")
        args = parser.parse_args()
        if args.switch:
            measure_switch(args.switch, args.capture, args.long)
        else:
            run(args)
