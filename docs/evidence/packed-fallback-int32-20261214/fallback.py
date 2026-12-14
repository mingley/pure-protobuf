"""Run the same PK-04ay controls, paired timings and separate consumer links."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
PRIOR = HERE.parent / "packed-forward-int32-20261214"
sys.path.insert(0, str(PRIOR))
import forward32

suite = forward32.suite
suite.HERE = HERE / suite.HERE.relative_to(PRIOR)
suite.collect.BASE = "6026cdb5da8b8c6da3689d9f8f6d88595f95cabe"

if __name__ == "__main__":
    suite.main()
