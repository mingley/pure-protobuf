"""Save the client's getrusage deltas alongside the eight-upload timings."""
import csv
import json
from pathlib import Path
import sys


def collect(runs):
    fields = ["user_us", "system_us", "voluntary", "involuntary"]
    out = csv.writer(sys.stdout, lineterminator="\n")
    out.writerow(["codec", "calls", "repeat", "client", "server", "rpc_s", *fields])
    for codec in ("prost", "pbrs"):
        for prefix in ("", "uploads-"):
            directory = runs / f"{prefix}{codec}"
            with (directory / "samples.csv").open() as stream:
                for row in csv.DictReader(stream):
                    if (row["shape"], row["stream_messages"]) != ("client_stream", "8"):
                        continue
                    keys = ("repeat", "shape", "stream_messages", "client", "server")
                    path = directory / "-".join(row[k] for k in keys) / row["calls"] / "run.json"
                    report = json.loads(path.read_text())
                    assert report["passed"] and report["client_exit_code"] == 0
                    assert float(row["client_cpu_s"]) == report["client_lifetime_cpu_seconds"]
                    usage = report["client_rusage"]
                    out.writerow([codec, row["calls"], row["repeat"], row["client"], row["server"],
                                  row["rpc_s"], *(usage[k] for k in fields)])


if __name__ == "__main__":
    collect(Path(sys.argv[1]))
