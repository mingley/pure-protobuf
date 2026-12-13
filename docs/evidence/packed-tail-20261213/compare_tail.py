"""Check the packed read matrix, including both sides of the final 16-byte window."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-mask-20261213"))
from check import report

# Leading ten-byte IDs leave a one-byte tail at lengths 46–49 and 56–59.
# Also time the adjacent lengths where the scalar path must handle a wide ID.
for length in (45, 46, 47, 48, 49, 50, 55, 56):
    report.FULL[f"readrear{length}"] = 20000
    report.EDITS[f"appendrear{length}"] = 16000
report.shared.CASES = report.FULL | report.EDITS | report.CONTROLS

if __name__ == "__main__":
    if len(sys.argv) == 1:
        for variant in ("trial", "outlined"):
            print("Results for", variant)
            sys.argv[1:] = ["--results", str(HERE / variant)]
            report.main()
    else:
        report.main()
