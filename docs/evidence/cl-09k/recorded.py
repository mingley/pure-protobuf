"""Check the recorded CL-09k schedules, binary identities and timing controls."""
import json
from pathlib import Path

from replay import replay
from run import check


def fields(name):
    return dict(line.split() for line in (HERE / name).read_text().splitlines())


HERE = Path(__file__).resolve().parent
SCHEDULE = {"cg": (512, 2, [52]), "count": (1024, 2, [52, 1021]), "time": (8192, 4, [52])}


def recorded():
    binaries = {name: digest for digest, name in fields("binaries.sha256").items()}
    check(len(binaries) == 4, "expected four distinct builds")
    pre, post = fields("pre"), fields("post")
    for key in ("nr_throttled", "throttled_usec"):
        check(pre[key] == post[key], "throttling changed during timing")
    check(int(post["nr_periods"]) > int(pre["nr_periods"]), "invalid CPU window")
    tests = (HERE / "policy_retry.txt").read_text().splitlines()
    check(sum(line.endswith(" ... ok") for line in tests) == 90 and
          "test bidi_idle_upload_observes_cancel_after_repeated_exchanges ... ok" in tests and
          tests[-1].startswith("test result: ok. 90 passed; 0 failed;"), "bad test record")

    for mode, (n, repeats, widths) in SCHEDULE.items():
        variant = "count" if mode == "count" else "time"
        pins = dict(peer=binaries["base/time"], base=binaries[f"base/{variant}"],
                    wait=binaries[f"client/{variant}"])
        rows = [json.loads(line) for line in (HERE / f"{mode}.jsonl").read_text().splitlines()]
        check(all(row["sha256"] == pins and (row["server_cpu"], row["client_cpu"]) == (2, 3)
                  for row in rows), "wrong binary or CPU assignment")
        yield from replay(rows, mode=mode, n=n, rep=repeats, warm=64, width=widths)


if __name__ == "__main__":
    for summary in recorded():
        print(json.dumps(summary, sort_keys=True))
