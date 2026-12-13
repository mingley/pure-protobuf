"""Compare parse, full read and drop with both input ownership modes."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-getter-20261213"))
import report

if __name__ == "__main__":
    report.FULL = {k: n for k, n in report.FULL.items() if k.startswith(("share", "slice", "frame"))}
    for mode in ("slice", "share"):
        for layout, sizes in (("split", (4, 5, 6, 8)), ("three", (6, 9, 12)), ("eight", (24, 32))):
            for n in sizes:
                report.FULL[mode + layout + str(n)] = 20000
    # Keep the entire previous matrix. Isolate the new path with four
    # and nine single-byte values, four two-byte values and one nine-byte
    # value. Check a singleton, both sides of ten, and a full SIMD block.
    widths = (("ones", 1), ("ones", 4), ("ones", 9), ("ones", 10), ("ones", 16),
              ("pairs", 4), ("nine", 1), ("negative", 1))
    for shape, n in widths:
        report.FULL[f"read{shape}{n}"] = 20000
    report.EDITS = {"appendblend16": 16000}
    report.CONTROLS.update(cachedblend256=50000, readfront48=20000, readrear48=20000, readnegative256=4000)
    report.shared.CASES = report.FULL | report.EDITS | report.CONTROLS
    report.shared.READS = tuple(
        f"{mode}{layout}_{n}" for mode in ("share", "slice")
        for layout, n in (("split", 4), ("split", 5), ("split", 6), ("split", 8), ("three", 9),
                          ("eight", 16), ("eight", 24))
    )
    report.shared.READS += tuple(f"read{shape}_{n}" for shape, n in widths)
    if len(sys.argv) == 1:
        sys.argv.extend(["--results", str(HERE / "validation" / "generated")])
    report.main()
