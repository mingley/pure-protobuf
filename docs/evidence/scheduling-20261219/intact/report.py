"""Verify the fixed-peer samples and print within-block comparisons."""
import csv
from pathlib import Path
from statistics import median
import sys

SERVERS = ["before", "native", "tonic"]
CPU = ["1,2", "3,4"]


def load(path, count):
    timed = count == 12
    clients = ["before", "tonic"] if timed else ["native"]
    table = {(c, s): {} for c in clients for s in SERVERS}
    for r in csv.DictReader(path.open()):
        b = int(r["repeat"])
        cell = table[r["client"], r["server"]]
        assert b not in cell and b in range(count)
        placement = (b if timed else b // 2) % 2
        assert r["server_cpus"] == CPU[placement] and r["client_cpus"] == CPU[1 - placement]
        assert r["client_codec"] == r["server_codec"] == "prost"
        assert r["shape"] == "server_stream" and r["compression"] == "identity"
        assert r["tls"] == r["direct_replies"] == "False" and r["first_response"] == "True"
        assert r["noise"] == str(path.stem == "noise")
        assert [int(r[k]) for k in ("stream_messages", "payload_bytes", "workers",
                                     "connections", "in_flight")] == [64, 131072, 2, 1, 4]
        assert (int(r["calls"]), int(r["warmup_rpcs"])) == ((432, 24) if timed else (36, 0))
        if timed:
            for prefix in ("", "first_"):
                assert 0 < int(r[prefix + "p50_ns"]) <= int(r[prefix + "p99_ns"])
            assert all(float(r[k]) > 0 for k in ("rpc_s", "client_cpu_s", "server_cpu_s"))
        else:
            # Count the complete payload of every message and at most one split header.
            direct = int(r["chunk_slices"])
            assert 0 <= direct <= 2304
            assert int(r["chunk_slice_bytes"]) == direct * 131080
            extra = int(r["chunk_slice_bytes"]) + int(r["carry_bytes"]) - 302008320
            assert 0 <= extra <= 5 * 2304
        cell[b] = r
    assert all(len(c) == count for c in table.values())
    return table


def ratios(rows, ref, key):
    return [float(rows[b][key]) / float(ref[b][key]) for b in rows]


def change(rows, ref, key):
    return f"{100 * (median(ratios(rows, ref, key)) - 1):+.1f}%"


def col(rows, key):
    return [float(row[key]) for row in rows.values()]


def report_copies(directory):
    print("| Input | Server | Median appended bytes | Min | Max | Direct slices | Change |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: |")
    for kind in ("zero", "noise"):
        table = load(directory / f"{kind}.csv", 6)
        for (_, server), rows in table.items():
            carry = col(rows, "carry_bytes")
            slices = median(col(rows, "chunk_slices"))
            delta = change(rows, table["native", "before"], "carry_bytes")
            print(f"| {kind} | {server} | {median(carry):,.1f} | {min(carry):,.0f} | "
                  f"{max(carry):,.0f} | {slices:,.1f} | {delta} |")


def report(directory):
    report_copies(directory)
    print()
    print("| Client | Server | RPC/s | Rate | Wins | Server CPU | Client CPU | First p50 | End p50 |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    table = load(directory / "fixed.csv", 12)
    for (client, server), rows in table.items():
        ref = table[client, "before"]
        rate = ratios(rows, ref, "rpc_s")
        costs = [change(rows, ref, k) for k in ("server_cpu_s", "client_cpu_s", "first_p50_ns", "p50_ns")]
        wins = "—" if server == "before" else f"{sum(v > 1 for v in rate)}/12"
        print(f"| {client} | {server} | {median(col(rows, 'rpc_s')):,.1f} | "
              f"{median(rate):.3f}× | {wins} | " + " | ".join(costs) + " |")


if __name__ == "__main__":
    if sys.argv[2:] == ["--copies"]:
        report_copies(Path(sys.argv[1]))
    else:
        report(Path(sys.argv[1]))
