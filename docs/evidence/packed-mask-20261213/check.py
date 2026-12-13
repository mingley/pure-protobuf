"""Keep the PK-04y paired comparison and include fragmented 48-byte prefixes."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-getter-20261213"))
import report

# These four cases take 48 payload bytes for both batches and individual
# latency. Other PK-04y cases keep their original iteration and input sizes.
report.shared.READS = ("readfront", "readrear", "readtwo", "appendrear")
report.FULL.update(readone48=20000, readtwo48=20000, readthree48=20000)
report.EDITS.update(appendfront48=16000, appendrear48=16000, appendone48=16000,
                    appendtwo48=16000, appendthree48=16000)
report.shared.CASES = report.FULL | report.EDITS | report.CONTROLS

if __name__ == "__main__":
    if len(sys.argv) == 1:
        sys.argv.extend(["--results", str(HERE)])
    report.main()
