"""Export saved counters in devloop/1 format for the stock comparator."""
import argparse
from pathlib import Path
import sys

here = Path(__file__).resolve().parent
sys.path.insert(0, str(here.parent))
import check  # register all ten widths and the mixed input before exporting
import devloop


def main():
    pins = {
        "xor": "b90f023ad96e530c0d786778c9873ccaa1dbd3b6",
        "window": "f36ffb00903c9e44ee40246c7d52acea9cea213c",
    }
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", choices=pins)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    if len(check.measure.CASES) != 23:
        raise ValueError("expected the full merge matrix")
    devloop.HERE = here / args.version
    args.out.mkdir()
    devloop.export(args.out, "base", "ab8e90328d0eb94917cbb7e0f54b1aa5458f2f82")
    devloop.export(args.out, "trial", pins[args.version])


if __name__ == "__main__":
    main()
