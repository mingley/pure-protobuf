"""Rebuild reader-turn tables using the same scripts as the baseline."""
import argparse
import csv
import gzip
import json
from pathlib import Path
import re
from runpy import run_path
from statistics import median
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
SCRIPT = ROOT.parent / "admission-queue" / "indexed"
OLD = "eb064ec5dfc2ae00b1d8ea7d8d05531a85e50545"
TESTS = "59e0a7fbbc7ba50cab7cb604561819f8017e9349"
FIRST = "c27ce80824537db8d4d4dcef3b2db0de61323775"
SINGLE = "5d12167184171a111e77c948b207bbd46537c9e3"
BANDS = "33911a8284fb4f13cbba8cd050867b488ac0d873"
PRE = "f47e63c3aa079dd40aa2d5027a315faba742595c"
NEW = "9561e10120e3a81f6d4b37bf705421830df9aaa3"
CHALLENGE_BASE = "6d02173e8429da98837f8d8410b2c161e6b2b9ea"
REVISIONS = {"before": TESTS, "first": FIRST, "single": SINGLE, "bands": BANDS,
             "pre": PRE, "candidate": NEW}
KEYS = ["two_reply_burst_" + name for name in (
        "all_readers_already_waiting", "independent_readers_current_thread",
        "independent_readers_two_workers", "rejects_140th_unread_second_frame",
        "reading_one_allows_exactly_one_more")]


def table(mode="serial"):
    keys = KEYS
    result = []
    for label, sha in REVISIONS.items():
        if mode == "serial":
            log = ROOT / f"{label}.log.gz"
            expected = 25
        elif sha in (SINGLE, BANDS, NEW):
            log = ROOT / f"{label}-{mode}.log.gz"
            expected = 100 if sha == SINGLE else 1100
        else:
            continue
        runs = gzip.decompress(log.read_bytes()).decode().split("running 5 tests\n")
        assert len(runs) == expected + 1 and not runs[0].strip()
        for i, run in enumerate(runs[1:]):
            cases = re.findall(r"test h2_backend::response_reserve_tests::(\w+) \.\.\. (\w+)", run)
            status = dict(cases)
            assert len(cases) == len(keys) and set(status) == set(keys)
            failed = sum(s == "FAILED" for s in status.values())
            assert f"{5 - failed} passed; {failed} failed; 0 ignored" in run
            assert ("too_many_data_frames" in run) == bool(failed)
            assert all(v in ("ok", "FAILED") for v in status.values())
            assert [status[k] for k in keys[-2:]] == ["ok", "ok"]
            if sha in (BANDS, PRE, NEW):
                assert not failed
            result.append([sha, i, *(status[k] for k in keys)])
    return [["revision", "iteration", *keys], *result]


def stress():
    out = [["revision", "affinity", "trials", *KEYS]]
    for mode in ("pinned", "normal"):
        runs = table(mode)[1:]
        for sha in (SINGLE, BANDS, NEW):
            selected = [row[2:] for row in runs if row[0] == sha]
            out.append([sha, mode, len(selected), *(col.count("ok") for col in zip(*selected))])
    return out


def check_load(folder, revision, baseline=OLD, label="candidate"):
    peer = folder / "peer"
    with tempfile.TemporaryDirectory() as tmp:
        command = [sys.executable, "-B", SCRIPT / "compare.py", peer / "reports.jsonl.gz", tmp]
        output = subprocess.check_output(command).decode()
        assert output.replace("indexed", label) == (peer / "cases.md").read_text()
        saved = (Path(tmp) / "calls.csv").read_text().replace(",indexed,", f",{label},")
        assert saved == (peer / "calls.csv").read_text()
    with (peer / "binaries.sha256").open() as hashes:
        arms = [line.split() for line in hashes]
    assert [label for _, label in arms] == [baseline, revision]
    with gzip.open(peer / "reports.jsonl.gz") as stream:
        identity = json.loads(next(stream))["identity"]
    assert [identity["before"], identity["indexed"]] == [sha for sha, _ in arms]
    if label in ("ordered", "probe", "challenge"):
        return
    trace = folder / "trace"
    with gzip.open(trace / "reports.jsonl.gz") as stream:
        assert json.loads(next(stream))["builds"] == [sha for sha, _ in arms]
    command = [sys.executable, "-B", SCRIPT / "saturation.py", trace / "reports.jsonl.gz"]
    output = subprocess.check_output(command).decode()
    assert output.replace("indexed", label) == (trace / "cases.md").read_text()


def check_tests(folder, revision):
    unit, miri = (1113, 91) if revision == SINGLE else (1115, 93)
    with (folder / "tests.csv").open() as stream:
        suites = list(csv.reader(stream))
    with (SCRIPT / "tests.csv").open() as stream:
        baseline = list(csv.reader(stream))
    assert len(suites) == 28 and suites[1] == ["pbrs_grpc", str(unit), "0", "0", "0", "0"]
    assert suites[0] == baseline[0] and sorted(suites[2:]) == sorted(baseline[2:])
    with (folder / "interop.csv").open() as stream:
        peers = list(csv.reader(stream))
    with (SCRIPT / "interop.csv").open() as stream:
        previous = list(csv.reader(stream))
    assert len(peers) == 190 and all(x[0] == revision for x in peers[1:])
    assert peers[0] == previous[0] and sorted(x[1:] for x in peers[1:]) == sorted(
        x[1:] for x in previous[1:])
    for data, count in (
        ((folder / "miri.txt").read_text(), miri),
        (gzip.decompress((folder / "all-features.log.gz").read_bytes()).decode(), unit + 66),
    ):
        assert data.splitlines()[0] == revision
        assert sum(line.endswith(" ... ok") for line in data.splitlines()) == count
        assert f"test result: ok. {count} passed; 0 failed; 0 ignored;" in data
    with tempfile.TemporaryDirectory() as tmp:
        report = Path(tmp) / "report.json"
        for name in ("current-h2-soak", "grpc-resource-campaign"):
            report.write_bytes(gzip.decompress((folder / f"{name}.json.gz").read_bytes()))
            data = json.loads(report.read_bytes())
            assert data["source"]["commit"] == revision and not data["source"]["dirty"]
            assert data["smoke"]["status"] == "passed" and not data["qualification"]["qualified"]
            drains = [e for e in data["events"] if e["phase"] == "drain"]
            assert drains and max(e["tokio_alive_tasks"] for e in drains) <= 1
            assert all(e[key] == 0 for e in drains for key in (
                "client_byte_tokens", "server_byte_tokens", "client_allocated_bytes",
                "server_allocated_bytes", "observed_streaming_calls_active"))
            subprocess.run([sys.executable, "-B", ROOT.parents[3] / "scripts" / (name + ".py"),
                            "--validate", report], check=True)
    print(revision[:8], "tests and interop matched. Both short campaigns passed.")


def check_overview():
    guide = Path("docs/benchmarks/README.md").read_text()
    home = Path("README.md").read_text()
    for codec in ("prost", "pbrs"):
        rates = subprocess.check_output([sys.executable, "-B", ROOT.parent / "rates.py",
                                         ROOT / f"{codec}.csv"], text=True)
        assert rates.strip() in guide
    summary = run_path(str(ROOT.parent / "rates.py"))["summary"]
    pairs = {row[0]: row for row in summary(ROOT / "prost.csv")}
    labels = {"Unary": "unary", "Server × 4": "4 streamed replies",
              "Server × 128": "128 streamed replies", "Client × 128": "128 uploads",
              "Ping-pong × 8": "8 ping-pongs"}
    for case, label in labels.items():
        _, _, native, tonic, _, pair, *_ = pairs[case]
        assert f"| gRPC · {label} | RPC/s | {native} | Tonic | {tonic} | {pair} |" in home
    with (ROOT / "peer/calls.csv").open() as stream:
        rows = {(r["case"], r["client"], int(r["block"])): r for r in csv.DictReader(stream)}
    for case, label in (("below", "128"), ("double", "512"), ("quad", "1,024"),
                        ("no-gap", "512, no pause")):
        clients = ("before", "candidate", "tonic")
        def values(client, key):
            return [float(rows[case, client, i][key]) for i in range(6)]

        assert all(min(values(client, "valid")) == 1 for client in clients)
        qps = values("candidate", "qps")
        columns = [label, f"{median(qps):,.0f}"]
        for peer in ("before", "tonic"):
            ratio = median(x / y for x, y in zip(qps, values(peer, "qps"), strict=True))
            columns.append(f"{ratio:.3f}×")
        columns.extend(f"{median(values(c, 'first99')):.3f}" for c in clients)
        assert "| " + " | ".join(columns) + " |" in guide
    print("Both overview matrices, fixed-peer table and home page matched.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--current", action="store_true", help="also check the current benchmark guide and home page")
    args = parser.parse_args()
    for path, rows in (("readers.csv", table()), ("stress.csv", stress())):
        with (ROOT / path).open() as f:
            assert list(csv.reader(f)) == [list(map(str, row)) for row in rows]
    print("All 150 serial runs and 4600 concurrent runs matched.")
    for name, expected in (("stall", "FAILED"), ("resumed", "ok")):
        data = (ROOT / f"{name}.log").read_text()
        assert f"reader_turn_does_not_block_shutdown ... {expected}" in data
    for folder, revision in ((ROOT / "single", SINGLE), (ROOT, NEW)):
        check_load(folder, revision)
        check_tests(folder, revision)
    with (SCRIPT / "allocations.csv").open() as stream:
        reference = [x for x in csv.DictReader(stream) if x["arm"] == "reuse"]
    assert len(reference) == 49
    for folder, label in (("ordered", "ordered"), ("probes", "probe"), ("challenge", "challenge")):
        trial = ROOT / folder
        check_load(trial, "trial.patch", CHALLENGE_BASE if label == "challenge" else NEW, label)
        with (trial / "allocations.csv").open() as stream:
            costs = list(csv.DictReader(stream))
        assert len(costs) == 2 * len(reference)
        for old, new, expected in zip(costs[:49], costs[49:], reference, strict=True):
            assert old == dict(expected, arm="before")
            assert new["arm"] == "reuse"
            assert all(old[k] == new[k] for k in ("waiters", "phase", "token_bytes", "calls"))
            if old["phase"] != "cold":
                assert old["requested_bytes"] == new["requested_bytes"]
    print("Fixed-peer, first-rejection and queue allocation tables matched.")
    trial = ROOT / "probes"
    assert "1119 passed; 0 failed" in gzip.decompress((trial / "tests.log.gz").read_bytes()).decode()
    assert "admission_turn_repeated_overtaking_schedule ... ok" in (trial / "repeated.log").read_text()
    print("The wider probes and repeated overtakes matched.")
    for name, count in (("tests", 1120), ("stalls", 1122), ("overtake", 1123)):
        path = ROOT / "challenge" / f"{name}.log.gz"
        run = gzip.decompress(path.read_bytes()).decode()
        assert f"{count} passed; 0 failed" in run
        assert run.count(" ... ok\n") == count
    assert "admission_turn_repeated_overtaking_after_driver_challenge ... ok" in run
    print("The challenge, stalled driver and second overtaking schedule matched.")
    probe = ROOT / "overtakes"
    subprocess.run([sys.executable, "-B", probe / "admission_trace.py", "--self-test"], check=True)
    output = subprocess.check_output([sys.executable, "-B", probe / "summary.py",
                                      probe / "summary.jsonl.gz"])
    assert output == (probe / "cases.md").read_bytes()
    with gzip.open(probe / "summary.jsonl.gz") as stream:
        binaries = json.loads(next(stream))["binaries"]
    hashes = dict(line.split() for line in (probe / "binaries.sha256").read_text().splitlines())
    assert hashes[binaries["server"]] == OLD and hashes[binaries["probe"]] == "probe"
    print("All 24 diagnostic summaries matched.")
    for codec in ("prost", "pbrs"):
        path = ROOT / f"{codec}.csv"
        tables = subprocess.check_output([sys.executable, "-B", "bench/tables.py",
                                          "rpc", path, "--blocks", "6"])
        assert tables == (ROOT / f"{codec}.md").read_bytes()
        print(codec, "486 samples matched the detailed tables.")
        report = subprocess.check_output([sys.executable, "-B", "bench/tables.py", "rpc",
                                          ROOT / f"uploads-{codec}.csv", "--uploads", "8", "--blocks", "8"])
        assert report == (ROOT / f"uploads-{codec}.md").read_bytes()
    uploads = subprocess.check_output([sys.executable, "-B", ROOT / "uploads.py"])
    assert uploads == (ROOT / "uploads.md").read_bytes()
    print("All longer upload comparisons matched.")
    workers = ROOT / "workers"
    repeat = subprocess.check_output([sys.executable, "-B", workers / "report.py",
                                      workers / "samples.csv"])
    assert repeat == (workers / "cases.md").read_bytes()
    print("All 256 worker runs matched.")
    if args.current:
        check_overview()


if __name__ == "__main__":
    main()
