"""Run the same PK-04az controls, paired timings and separate consumer links."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
PRIOR = HERE.parent / "packed-forward-int32-20261214"
sys.path.insert(0, str(PRIOR))
import forward32

suite = forward32.suite
suite.HERE = HERE / suite.HERE.relative_to(PRIOR)
suite.collect.BASE = "a77de11dfdb5458ae3e6c65a495e42d880f02078"

if __name__ == "__main__":
    suite.main()
