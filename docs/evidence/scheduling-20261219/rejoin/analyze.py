"""Check the raw process and counter records, then report every native run."""
import csv
import json
import sys
from pathlib import Path
from statistics import median

root = Path(sys.argv[1])
n = 36 * 64
payload = 131072
for _ in range(2):
    payload += 1 + (payload.bit_length() + 6) // 7
assert payload == 131080
buckets = ("over_queue_cap", "more_than_two_parts", "header_only",
           "matching_prefix", "empty_queue", "different_tail")
diagnostics = []
for pattern in ("zero", "noise"):
    with (root / pattern / "samples.csv").open() as f:
        rows = list(csv.DictReader(f))
    assert len(rows) == 18
    peers = ("native", "tonic", "before")
    assert sorted((int(r["repeat"]), r["server"]) for r in rows) == sorted(
        (b, p) for b in range(6) for p in peers)
    native = []
    for r in rows:
        server = r["server"]
        repeat = int(r["repeat"])
        assert (r["client"], r["client_codec"], r["server_codec"], r["compression"]) == (
            "native", "prost", "prost", "identity")
        assert (r["shape"], r["stream_messages"], r["payload_bytes"], r["calls"]) == (
            "server_stream", "64", "131072", "36")
        assert (r["in_flight"], r["connections"], r["workers"], r["warmup_rpcs"]) == (
            "4", "1", "2", "0")
        assert (r["first_response"], r["tls"], r["direct_replies"], r["noise"]) == (
            "True", "False", "False", str(pattern == "noise"))
        assert (r["server_cpus"], r["client_cpus"]) == (
            ("3,4", "1,2") if repeat in (2, 3) else ("1,2", "3,4"))
        folder = root / pattern / f"{repeat}-server_stream-64-native-{server}" / "36"
        raw = json.loads((folder / "run.json").read_text())
        assert raw["passed"] and raw["server_exit_before_teardown"] is None
        assert raw["client_exit_code"] == 0
        metrics = raw["metrics"]
        assert metrics["successful_rpcs"] == 36
        assert metrics["first_response_samples"] == 36
        if pattern == "noise":
            assert metrics["payload_validation"] == "full-body"
        c = metrics["client_frame_counts"]
        for key in ("carry_calls", "carry_bytes", "chunk_slices", "chunk_slice_bytes"):
            assert int(r[key]) == c[key]
        assert c["chunk_slice_bytes"] == c["chunk_slices"] * payload
        assert n * payload <= c["carry_bytes"] + c["chunk_slice_bytes"] <= n * (payload + 5)
        if server == "before":
            continue
        lines = [s[7:] for s in (folder / "server.stdout").read_text().splitlines()
                 if s.startswith("REJOIN ")]
        assert len(lines) == 1 and raw["server_teardown_exit_code"] == 0
        obs = json.loads(lines[0])
        assert all(type(v) is int and v >= 0 for v in obs.values())
        assert obs["invalid_ticket"] == 0
        assert obs["split_messages"] == sum(obs[key] for key in buckets)
        assert obs["matching_payload_bytes"] == obs["matching_prefix"] * payload
        if server == "tonic":
            assert not any(obs.values())
            continue
        assert 0 < obs["split_messages"] <= n
        assert obs["matching_prefix"] <= n - c["chunk_slices"]
        assert obs["matching_payload_bytes"] <= c["carry_bytes"]
        row = dict(pattern=pattern, repeat=repeat, server_cpus=r["server_cpus"],
                   client_cpus=r["client_cpus"], messages=n, **obs,
                   carry_calls=c["carry_calls"], carry_bytes=c["carry_bytes"],
                   unsliced=n-c["chunk_slices"],
                   share_of_splits=obs["matching_prefix"]/obs["split_messages"],
                   share_of_carry=obs["matching_payload_bytes"]/c["carry_bytes"])
        native.append(row)
        diagnostics.append(row)
    print(pattern)
    print("block splits matching empty different multi header oversize carry_bytes matched_payload share_of_carry")
    for row in native:
        print(*(row[k] for k in ("repeat", "split_messages", "matching_prefix", "empty_queue",
                                  "different_tail", "more_than_two_parts", "header_only",
                                  "over_queue_cap", "carry_bytes", "matching_payload_bytes")),
              f"{row['share_of_carry']:.2%}")
    for peer in peers:
        print(peer, "median carry", median(int(r["carry_bytes"]) for r in rows if r["server"] == peer))
    for key in ("split_messages", "matching_prefix", "matching_payload_bytes",
                "share_of_splits", "share_of_carry", "empty_queue", "more_than_two_parts"):
        values = [r[key] for r in native]
        print(key, "min/median/max", min(values), median(values), max(values))
with (root / "rejoin.csv").open("w", newline="") as f:
    writer = csv.DictWriter(f, list(diagnostics[0]), lineterminator="\n")
    writer.writeheader()
    writer.writerows(diagnostics)
