"""Compare three caller output policies for the same generated second write."""
import argparse
from pathlib import Path
import sys
import warm

suite = warm.suite
suite.cases.clear()
groups = [("shareshort", 9), ("sharewide", 5), ("sharelate", 9),
          ("late", 9), ("sharelatefull", 9), ("full", 16)]
modes = ("again", "reuse", "reserve")
for prefix, size in groups:
    for op in modes:
        suite.cases[f"{prefix}{op}{size}"] = 2048
suite.HERE = warm.HERE / "reuse"


def span(samples):
    return f"{min(samples):.3f}–{max(samples):.3f}"


def show():
    import report

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, default=suite.HERE)
    parser.add_argument("cases", nargs="*", help="show CPU, elapsed, p50 and p99 by case")
    args = parser.parse_args()
    hashes, work = report.work(args.results)
    samples = report.read_times(args.results, hashes)
    extra = report.read_times(args.results / "extra", hashes)
    samples += extra
    if len({s["cpu"] for s in samples}) != 4:
        raise ValueError("expected four CPUs")
    print("Old and new label two links of the same runtime.")
    print("Throttle events", *(s["throttled"] for s in samples))
    print("CPU and elapsed ratios on two links and four logical CPUs")
    if args.cases:
        for case in args.cases:
            if case not in suite.cases:
                raise SystemExit("Choose a case printed by reuse.py without arguments")
            report.detail(samples, work, case)
        return
    print("Work shows instructions on each link followed by allocation calls and total bytes.")
    print("The last two columns compare output policies within pbrs.")
    print("case                    pbrs work       Prost work      Prost / pbrs   fresh / this   sized / this")
    for prefix, size in groups:
        for mode in modes:
            case = f"{prefix}{mode}{size}"
            peer = [report.versus_prost(s["rows"], case, "rpc", link, k)
                    for s in samples for link in report.BUILDS for k in (1, 2)]
            policies = []
            for other in ("again", "reserve"):
                ratios = [report.ratio(s["rows"], f"{link}/{prefix}{other}{size}/pbrs/rpc",
                                       f"{link}/{case}/pbrs/rpc", k)
                          for s in samples for link in report.BUILDS for k in (1, 2)]
                policies.append(span(ratios))
            print(f"{case:24} {cost(work, case, 'pbrs'):15} {cost(work, case, 'prost'):15}",
                  span(peer), *policies)


def cost(work, case, peer):
    first, second = (work[f"{link}/{case}/{peer}/rpc"] for link in ("old", "new"))
    if first[1:] != second[1:]:
        raise ValueError("allocations differ across links")
    return f"{first[0]:g}/{second[0]:g} {first[1]:g}/{first[2]:g}B"


if __name__ == "__main__":
    if sys.argv[1:2] == ["collect"]:
        suite.main()
    else:
        show()
