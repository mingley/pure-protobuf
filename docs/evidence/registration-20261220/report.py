"""Validate all fixed-peer runs and print per-case tables. Run without -O."""
import argparse
import gzip
import json
import math
from pathlib import Path
from statistics import median

from load import ARMS, CASES, DURATION, WARMUP, order


def read(path):
    if path.is_dir():
        for file in sorted(path.glob("*.json.gz")):
            yield json.loads(gzip.decompress(file.read_bytes()))
    else:
        with gzip.open(path, "rt") as f:
            for line in f:
                yield json.loads(line)


def validate(row, case, *, server_trial=False):
    name, shape, _, req, resp, _, rate, _ = case
    arm = row["arm"]
    assert row["transport"] == ("tonic" if arm in ("tonic", "tonic2") else "native")
    assert row["codec"] == ("pbrs" if name == "generated" and arm not in ("tonic", "tonic2") else "prost")
    m = row["metrics"]
    assert m["duration_nanos"] >= round(1e9 * DURATION)
    assert (m["payload_request_bytes"], m["payload_response_bytes"]) == (req, resp)
    assert (m["payload_pattern"], m["payload_seed"]) == ("noise", 20261026)
    assert m["payload_validation"] == "full-body" and m["warmup_successful_rpcs"] == WARMUP
    offered, ok, drops = m["offered_rpcs"], m["successful_rpcs"], m["queue_overflows"]
    assert m.get("first_unoffered_ns") is None
    if rate:
        period = round(1e9 / rate)
        assert offered == (round(1e9 * DURATION) - 1) // period + 1
    else:
        assert drops == 0
    failed = m["failed_rpcs"]
    assert m["unfinished_rpcs"] == m["timeouts"] == 0
    assert m["attempted_rpcs"] == m["dispatched_rpcs"] == m["completed_rpcs"] == ok + failed
    assert ok > 0 and offered == ok + failed + drops and drops == m["unstarted_rpcs"]
    errors = m["status_errors"].copy()
    assert errors.pop("QUEUE_OVERFLOW", 0) == drops
    assert all(v > 0 for v in errors.values()) and sum(errors.values()) == failed
    # A server under DATA pressure can close a connection. Preserve every error
    # and partial first reply. No other study permits failed dispatches.
    if failed:
        assert server_trial and name in ("delayed", "overload"), errors
    assert row["status"] == int(drops + failed > 0)
    assert math.isclose(m["throughput_qps"], ok * 1e9 / m["duration_nanos"])
    first_count = m.get("first_response_samples", 0)
    if shape == "server_stream":
        assert ok <= first_count <= ok + failed
    else:
        assert first_count == 0
    latency = m["e2e_latency_nanos"]
    assert 0 < latency["p50_nanos"] <= latency["p99_nanos"] <= latency["max_nanos"]
    assert 0 < row["client_cpu"] and 0 < row["server_cpu"] and row["server_peak_kib"] > 0
    lag = m["scheduling_lag_nanos"]
    assert 0 <= lag["p50"] <= lag["p99"] <= lag["max"]
    return dict(peak=lag["max"] / 1000, valid=(ok == offered and lag["max"] * 10 <= latency["p50_nanos"]),
                qps=m["throughput_qps"], offered=offered, ok=ok, drops=drops, failed=failed,
                p50=latency["p50_nanos"] / 1000, p99=latency["p99_nanos"] / 1000,
                first=m.get("first_response_latency_nanos", {}).get("p99_nanos", 0) / 1000,
                lag=m["scheduling_lag_nanos"]["p99"] / 1000,
                client=row["client_cpu"] * 1e6 / ok, server=row["server_cpu"] * 1e6 / ok,
                rss=row["server_peak_kib"] / 1024)


def records(entries):
    by_case = {case[0]: {} for case in CASES}
    first = next(e for e in entries if e["block"] == 0)
    hashes, masks = first["hashes"], first["masks"]
    assert len(set(hashes)) == len(hashes) == 2 and all(len(h) == 64 for h in hashes)
    cores = [set(map(int, s.split(","))) for s in masks]
    assert len(cores) == 2 and all(len(c) == 2 for c in cores) and not cores[0] & cores[1]
    subject = first.get("subject", "client")
    assert subject in ("client", "server")
    for e in entries:
        assert e.get("subject", "client") == subject
        block, case, rows = e["block"], tuple(e["case"]), e["rows"]
        assert e["hashes"] == hashes and e["masks"] == (masks[::-1] if block % 2 else masks)
        assert case in CASES and block not in by_case[case[0]]
        assert [r["arm"] for r in rows] == order(block, case)
        by_case[case[0]][block] = {
            r["arm"]: validate(r, case, server_trial=subject == "server") for r in rows
        }
    for runs in by_case.values():
        assert set(runs) == set(range(8))
    return by_case, hashes, masks, subject


def ratios(blocks, left, right, metric):
    return [blocks[b][left][metric] / blocks[b][right][metric] for b in range(8)]


def tables(by_case, hashes, masks, subject):
    label = subject.capitalize()
    title = ("Native and Tonic servers with a fixed Tonic client" if subject == "server" else
             "Client response registration with a fixed Tonic server")
    print(f"# {title}\n\nLocal dev-loop measurements. [Method and limits](README.md).\n")
    print("Binary SHA-256 for both controls and Tonic, then for the candidate.\n")
    for digest in hashes:
        print(f"- `{digest}`")
    print("\nEight 1.25 s windows per cell. Totals include all eight windows. Other columns")
    print("show medians of run summaries, plus the highest observed run p99. Latencies")
    print("are in µs from the scheduled arrival. First is first response p99. CPU is")
    print("process µs per success. RSS is peak server MiB. QPS includes drain time.")
    print("Drops are client admission overflows. Latencies include failed dispatches.\n")
    print(f"| Case | {label} | Offered | OK | Failed | Drops | QPS | p50 | p99 | Worst p99 | First | Lag p99 | Client CPU | Server CPU | RSS |")
    print("|---|---|" + "---:|" * 13)
    for name, blocks in by_case.items():
        for arm in ARMS:
            rows = [b[arm] for b in blocks.values()]
            v = {key: median(r[key] for r in rows) for key in rows[0]}
            total = " | ".join(str(sum(r[k] for r in rows)) for k in ("offered", "ok", "failed", "drops"))
            first = f"{v['first']:.1f}" if v["first"] else "–"
            print(f"| {name} | {arm} | {total} | {v['qps']:.0f} | {v['p50']:.1f} | {v['p99']:.1f} | "
                  f"{max(r['p99'] for r in rows):.1f} | {first} | {v['lag']:.1f} | "
                  f"{v['client']:.2f} | {v['server']:.2f} | {v['rss']:.1f} |")
    print("\n## Scheduled windows\n")
    print("A window passes this screen if every offer succeeds and maximum lag")
    print("is at most 10% of its end-to-end p50. Counts include all eight windows.\n")
    print(f"| Case | {label} | All offers succeeded | Passed | Worst lag (µs) |")
    print("|---|---|---:|---:|---:|")
    for name, *_, rate, _ in CASES:
        if rate:
            for arm in ARMS:
                rows = [b[arm] for b in by_case[name].values()]
                print(f"| {name} | {arm} | {sum(r['offered'] == r['ok'] for r in rows)} | "
                      f"{sum(r['valid'] for r in rows)} | {max(r['peak'] for r in rows):.1f} |")
    print("\n## Paired ratios\n")
    print("Each cell gives the median left/right ratio and the count of strictly better")
    print("windows for the left side out of eight. Higher QPS and lower CPU and p99 help.")
    print("The final pair runs identical code. Scheduled QPS can be limited by the offer")
    print("rate. Check drops and lag alongside latency.\n")
    print(f"| Case | Left / right | QPS | {label} CPU | p99 | First p99 |")
    print("|---|---|---:|---:|---:|---:|")
    for name, blocks in by_case.items():
        for a, b in (("after", "before"), ("after", "repeat"), ("after", "tonic"), ("repeat", "before")):
            cells = []
            for metric in ("qps", subject, "p99", "first"):
                if not blocks[0][a][metric]:
                    cells.append("–")
                    continue
                rs = ratios(blocks, a, b, metric)
                wins = sum(x > 1 if metric == "qps" else x < 1 for x in rs)
                cells.append(f"{median(rs):.3f} ({wins})")
            print(f"| {name} | {a} / {b} | " + " | ".join(cells) + " |")
    print("\n## CPU placement\n")
    print(f"Client CPUs `{masks[1]}` then `{masks[0]}`. The server uses the other pair.")
    print("Median paired after/before ratios over four windows per placement.\n")
    print(f"| Case | QPS | {label} CPU | p99 |")
    print("|---|---:|---:|---:|")
    for name, blocks in by_case.items():
        cells = []
        for metric in ("qps", subject, "p99"):
            rs = ratios(blocks, "after", "before", metric)
            cells.append(f"{median(rs[::2]):.3f} / {median(rs[1::2]):.3f}")
        print(f"| {name} | " + " | ".join(cells) + " |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path, nargs="?", default=Path(__file__).with_name("samples.jsonl.gz"))
    parser.add_argument("--archive", type=Path)
    if not __debug__:
        raise RuntimeError("run with assertions enabled")
    args = parser.parse_args()
    entries = list(read(args.data))
    tables(*records(entries))
    if args.archive:
        raw = b"".join(json.dumps(e, separators=(",", ":")).encode() + b"\n" for e in entries)
        args.archive.write_bytes(gzip.compress(raw, mtime=0))
