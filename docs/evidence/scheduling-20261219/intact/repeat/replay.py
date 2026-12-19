"""Compare reply sizes with fixed clients. Run from the repository root."""
import csv
from itertools import permutations, product
import json
from pathlib import Path
from runpy import run_path
from statistics import median
import sys
from types import SimpleNamespace

SERVERS = ("before", "native", "tonic")
CLIENTS = ("before", "tonic")
MASKS = ("1,2", "3,4")
WORK = {"large": (131072, False, 432), "noise": (131072, True, 432),
        "frame": (16384, False, 1024), "small": (1024, False, 4096)}


def planned():
    for index, order in enumerate(permutations(SERVERS)):
        for flip in range(2):
            block = index * 2 + flip
            clients = CLIENTS if (index + flip) % 2 else CLIENTS[::-1]
            for c, s in product(clients, order):
                yield block, c, s


def capture(folder, before, trial):
    smoke = run_path("scripts/grpc-load-smoke.py")
    measure = run_path("bench/rpc.py")["measure"]
    verify = run_path("bench/tables.py")["verify_rpc"]
    for name, (size, noise, count) in WORK.items():
        options = SimpleNamespace(calls=count, allocations=False, copy_client=None)
        root = folder / name
        root.mkdir(parents=True)
        path = root / "samples.csv"
        with path.open("x", newline="") as output:
            writer = None
            for block, c, s in planned():
                cell = dict(shape="server_stream", stream_messages=64, payload_bytes=size,
                            in_flight=4, connections=1, compression="identity", tls=False,
                            workers=2, noise=noise, warmup_rpcs=24, direct_replies=False,
                            first_response=True, repeat=block, server_cpus=MASKS[block % 2],
                            client_cpus=MASKS[1 - block % 2])
                folder_run = root / f"{block}-server_stream-64-{c}-{s}"
                folder_run.mkdir()
                server = trial if s == "native" else before
                pair = ("native" if c == "before" else c, "prost",
                        "native" if s == "before" else s, "prost")
                result = measure(smoke["run_cell"], options, folder_run, before, server, dict(cell, pair=pair))
                row = dict(client=c, client_codec="prost", server=s, server_codec="prost", **cell, **result)
                verify(smoke["validate_metrics"], path, {k: str(v) for k, v in row.items()}, count)
                commands = json.loads((folder_run / str(count) / "run.json").read_text())["commands"]
                assert Path(commands["client"][3]) == before and Path(commands["server"][3]) == server
                if writer is None:
                    writer = csv.DictWriter(output, fieldnames=row, lineterminator="\n")
                    writer.writeheader()
                writer.writerow(row)
                output.flush()


def report(folder):
    print("| Payload | Client | Server | RPC/s | vs before | Wins | vs Tonic | Wins | Server CPU | Client CPU | First p50 | End p50 |")
    print("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for name, (size, noise, count) in WORK.items():
        data = {(c, s): [] for c, s in product(CLIENTS, SERVERS)}
        with (folder / name / "samples.csv").open() as f:
            for row, (block, c, s) in zip(csv.DictReader(f), planned(), strict=True):
                assert (int(row["repeat"]), row["client"], row["server"]) == (block, c, s)
                assert (row["server_cpus"], row["client_cpus"]) == (MASKS[block % 2], MASKS[1 - block % 2])
                assert (int(row["payload_bytes"]), row["noise"], int(row["calls"])) == (size, str(noise), count)
                keys = ("workers", "in_flight", "connections", "stream_messages", "warmup_rpcs")
                assert [int(row[k]) for k in keys] == [2, 4, 1, 64, 24]
                assert row["server_codec"] == row["client_codec"] == "prost"
                assert row["compression"] == "identity" and row["shape"] == "server_stream"
                assert row["first_response"] == "True" and row["tls"] == row["direct_replies"] == "False"
                data[c, s].append(row)
        for (client, server), rows in data.items():
            def paired(key, reference):
                return [float(a[key]) / float(b[key]) for a, b in zip(rows, data[client, reference], strict=True)]
            rate = median(float(r["rpc_s"]) for r in rows)
            columns = [name, client, server, f"{rate:,.1f}"]
            for other in ["before", "tonic"]:
                ratios = paired("rpc_s", other)
                wins = f"{sum(x > 1 for x in ratios)}/12" if other != server else "—"
                columns.extend([f"{median(ratios):.3f}×", wins])
            for key in ["server_cpu_s", "client_cpu_s", "first_p50_ns", "p50_ns"]:
                columns.append(f"{100 * (median(paired(key, 'before')) - 1):+.1f}%")
            print("| " + " | ".join(columns) + " |")


if __name__ == "__main__":
    dest, *binaries = [Path(p).resolve() for p in sys.argv[1:]]
    if binaries:
        capture(dest, *binaries)
    report(dest)
