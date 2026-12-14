"""Check the timing losses on two additional logical CPUs with the same executables."""
import borrow
import report
import recheck

folder = borrow.HERE
recheck.BINS = dict(old="./old/field.time", new="./new/field.time",
                    old2="./old/mirror", new2="./new/mirror")
recheck.KEYS = [case + "/pbrs/rpc" for case in borrow.suite.cases]
recheck.ROUNDS = 10
original = report.load(folder / "recheck.json.gz")
extra = report.load(folder / "additional.json.gz")
if original["sha256"] != extra["sha256"]:
    raise ValueError("repeat executables differ")
if len({run["cpu"] for run in original["runs"] + extra["runs"]}) != 4:
    raise ValueError("expected four distinct logical CPUs")
recheck.replay(extra, folder)
