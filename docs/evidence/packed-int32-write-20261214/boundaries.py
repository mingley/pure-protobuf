"""Compare late two-byte values immediately around the 8-, 16- and 32-ID boundaries."""
from pathlib import Path
import sys

import int32 as study

collect = study.forward.prior.collect
cases = {f"sharelate{op}{n}": 2048
         for n in (7, 8, 9, 10, 15, 16, 17, 31, 32, 33)
         for op in ("first", "forward")}
collect.CASES = study.forward.prior.cases = cases
study.forward.prior.HERE = Path(__file__).resolve().parent / "boundaries"

if __name__ == "__main__":
    study.forward.prior.main()
