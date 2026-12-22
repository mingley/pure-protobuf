"""Check receive accounting for one RPC using each client. Run at the repo root."""
import fcntl
import json
import os
from pathlib import Path
import sys

sys.path.insert(0, str(Path("docs/evidence/registration-20261220").resolve()))
from load import CASES, run


def main(binary):
    name, shape, count, req, resp, _, _, gap = next(c for c in CASES if c[0] == "delayed")
    assert (shape, count, req, resp, gap) == ("server_stream", 2, 0, 64, 10)
    case = (name, shape, count, req, resp, 1, 1, gap)
    print("client budget offered successful failed errors")
    for client in ("tonic", "native"):
        for units in (0, 242, 243):
            row = run(binary, binary, "after", case, ["0,1", "2,3"], duration=0.1,
                      servers=True, frame_budget=units, fixed_client=client, warmup=0)
            m = row["metrics"]
            ok, failed = m["successful_rpcs"], m["failed_rpcs"]
            errors = m["status_errors"]
            print(client, units, m["offered_rpcs"], ok, failed, json.dumps(errors, sort_keys=True))
            assert m["offered_rpcs"] == m["completed_rpcs"] == ok + failed == 1
            assert m.get("warmup_successful_rpcs", 0) == m["queue_overflows"] == m["timeouts"] == 0
            assert failed == row["status"] == sum(errors.values()) == int(client == "tonic" and units < 243)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("run with assertions enabled")
    with open(os.getenv("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock"), "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        main(Path(sys.argv[1]))
