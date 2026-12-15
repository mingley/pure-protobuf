"""Repeat the 12 timing blocks with the original binaries on another CPU."""
import gzip
import hashlib
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "reflection-packed-insert"))
from compare import capture, read, show


def repeat(folder, record):
    path = folder / "repeat.json.gz"
    # The shared driver expects ./clocked and ./before/clocked. Work in a
    # separate directory to leave its primary paired.json.gz untouched.
    with TemporaryDirectory() as temp:
        work = Path(temp)
        for side in ("before", "after"):
            (work / side).symlink_to(folder / side)
        if record:
            affinity = sorted(os.sched_getaffinity(0))
            assert len(affinity) == 1 and not path.exists()
            for side, executable in (("before", "before/clocked"), ("after", "clocked")):
                run = read(folder / side / "data.json.gz")
                assert affinity != run["affinity"]
                assert hashlib.sha256((folder / executable).read_bytes()).hexdigest() == run["sha256"]["clocked"]
            (work / "clocked").symlink_to(folder / "clocked")
            for fixture in folder.glob("*.bin"):
                (work / fixture.name).symlink_to(fixture)
            (work / "cases.fds").symlink_to(folder / "cases.fds")
            original = Path.cwd()
            try:
                os.chdir(work)
                capture()
            finally:
                os.chdir(original)
            data = read(work / "paired.json.gz")
            data["affinity"] = affinity
            path.write_bytes(gzip.compress(json.dumps(data).encode(), mtime=0))
        else:
            (work / "paired.json.gz").symlink_to(path)
        print("Repeat CPU", read(path)["affinity"])
        show(work)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--capture":
        repeat(Path(sys.argv[2]).resolve(), True)
    elif len(sys.argv) <= 2:
        repeat(Path(sys.argv[1]).resolve() if len(sys.argv) == 2 else HERE, False)
    else:
        raise SystemExit("usage: repeat.py [--capture] [run-directory]")
