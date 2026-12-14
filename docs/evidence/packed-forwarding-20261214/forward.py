"""Measure populated Rpc32 forwarding or recheck the original PK-04aq consumer."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-byte-sibling-20261214"))
import study as prior

# Reuse the exact paired reporter, validation and peer order. Select
# cases before the reporter imports the harness and derives its expected keys.
if sys.argv[1:2] == ["original"]:
    del sys.argv[1]
    prior.HERE = HERE / "original"
    cases = {k: prior.cases[k] for k in ("fullforward16", "sharefullforward16",
                                       "shareoverread1", "sharelargeparse1")}
else:
    prior.HERE = HERE
    cases = {}
    for owner in ("", "share"):
        for n in (0, 16):
            for op, batch in dict(parse=6000, forward=4000, first=2048,
                                  again=2048, hot=16000).items():
                cases[f"{owner}full{op}{n}"] = batch
        cases[owner + "splitread16"] = 5500
        cases[owner + "fullreadedit16"] = 4000
    # Keep the same wire while selecting Bytes for the sibling on both sides.
    for n in (0, 16):
        for op in ("parse", "forward", "first", "again", "hot"):
            key = f"sharefull{op}{n}"
            cases["selected" + key] = cases[key]
    cases.update(sharelargeparse1=2000, shareoverread1=12000, shareedgeparse1=12000,
                 shareoverparse16=12000, shareoverread16=12000, shareovercached16=90000)

prior.collect.CASES = prior.cases = cases


def stages():
    """Show CPU ratios and allocation costs for the current runtime together."""
    import report
    hashes, work = report.work(prior.HERE)
    captures = report.read_times(prior.HERE, hashes)
    cpus = [d["cpu"] for d in captures]
    print(f"Prost / pbrs CPU time on CPUs {cpus}. Above 1 favors pbrs.")
    print(f"{'case':31}  CPU {cpus[0]}  CPU {cpus[1]}   allocation requests / bytes (pbrs, Prost)")
    for case in cases:
        shape, = prior.shapes(case)
        ratios = [report.versus_prost(d["rows"], case, shape, "new") for d in captures]
        requests = []
        for key in prior.collect.cells(case):
            _, calls, size = work["new/" + key]
            requests.append(f"{calls:g} / {size:g}")
        print(f"{case:31} {ratios[0]:6.3f} {ratios[1]:6.3f}   "
              f"{requests[0]:>11}   {requests[1]:>11}")


if __name__ == "__main__":
    if sys.argv[1:] == ["stages"]:
        stages()
    else:
        prior.main()
