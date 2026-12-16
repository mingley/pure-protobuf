# Replaying the request and sibling checks

Run from the repository root on Python 3.11 or later. These commands are offline and read the compact captures.

```bash
d=docs/evidence/rx-10p
o=docs/evidence/rx-10o
python3 -B "$d/test_overlap.py"
python3 -B "$d/check_results.py"
for file in baseline results; do
    python3 -B "$o/summarize.py" --report "$d/$file.gz"
    python3 -B "$d/overlap.py" --report "$d/$file.gz"
done
```

The first report compares uninstrumented peers, repeats and traced runs within each block. The second splits slow calls by response depth, server, handler deferral and stream ID. Only pbrs records handler budget. A dash for Tonic means unobserved. The original compact RX-10o export omitted other calls' timestamps. Here baseline.gz reprocesses the original full RX-10o capture. results.gz adds the client write probe in a separate six-block run. Both use the same stock and instrumented Rust binaries from 525860a. The additional probe runs only on the traced client.

## New capture

Use an empty output directory on Linux x86-64, Rust 1.100.0, protoc 35.1, cached Cargo dependencies and a C compiler. Reuse the RX-10o directory containing stock, obs and socket.so as b to skip the Rust build. Use the same b for both captures. For a fresh baseline omit the run.py step only if you already have its full raw file.

```bash
set -euo pipefail
d=docs/evidence/rx-10p
o=docs/evidence/rx-10o
out=$(mktemp -d)
b="$out/build"
bash "$o/build.sh" "$b"
python3 -B "$d/probe.py" "$out/client.c"
cc -Wall -Wextra -Werror -O2 -fPIC -shared -pthread "$out/client.c" -o "$out/client.so"
taskset -c 0-3 python3 -B "$o/run.py" "$b" --blocks 6 --count 2048
python3 -B "$d/overlap.py" "$b/paired-2048-6.jsonl.gz" "$out/baseline.gz"
taskset -c 0-3 python3 -B "$d/requests_trace.py" "$b" "$out/client.so" "$out/pilot.gz" \
    --trace-only --count 128 --blocks 1
taskset -c 0-3 python3 -B "$d/requests_trace.py" "$b" "$out/client.so" "$out/paired.gz" \
    --count 2048 --blocks 6
python3 -B "$d/overlap.py" "$out/paired.gz" "$out/results.gz"
python3 -B "$o/summarize.py" --report "$out/results.gz"
```

The native Prost client sends a 1 KiB request body and expects four 1 KiB replies, with eight calls in flight, two Tokio workers per process and one plaintext loopback connection per launch. The runner checks all statuses, counts and lengths. Full input validation reuses RX-10o's socket and wake checks. Replaying the compact archive checks the selected records and counts but cannot reconstruct discarded calls. Keep raw traces local.

## Interpreting the intervals

The client extension reuses RX-10k's frame parser, rejects an extra connection and checks the HTTP/2 preface. A synthetic 24-byte record keeps write offsets exact. Only frame metadata and syscall intervals are recorded. Each odd stream ID must have HEADERS and 1,055 DATA payload bytes through END_STREAM. These include 1,024 body bytes, six bytes of nested field metadata, four five-byte response parameters and five bytes of gRPC framing.

Dispatch runs from the scheduled start to the first successful syscall carrying a request HEADERS byte. It includes client preparation and any time waiting for the writer. Stream allocation has no separate timestamp. The server can queue HEADERS before the last request write returns. For each call, bound the interval from the final HEADERS byte to queueing by max(0, queue − syscall return) and queue − syscall entry. Apply the same calculation separately to END_STREAM and final request DATA processing. These bounds include host scheduling and server work.

Select the 21 longest first-decode latencies per 2,048-call launch, breaking ties by stream ID. Split IDs 1–15 from later streams. Older means a smaller ID on the same connection. A sibling wait spans the exhausted poll ending to the next service poll. Intersect the union of waits with each phase. A call may overlap multiple phases. The shared-poll flag compares the target admission to the sibling's depleted poll among overlapping waits. Controls count later nondeferred calls outside the selected tail. Overlap alone cannot establish blocking or its cause.

For an optional response-side cross-check, compute the remaining time to the first DATA write after both producer entry and the first header write have begun. The producer may still have work to do before sending. The following uses the same selected calls.

```bash
PYTHONPATH="$d" python3 -B - "$d/baseline.gz" "$d/results.gz" <<'PY'
import gzip, json, sys
from statistics import median
from overlap import validate
for name in sys.argv[1:]:
    with gzip.open(name, "rt") as f:
        groups, _ = validate(list(map(json.loads, f)))
    for (depth, peer, depleted, first8), rows in sorted(groups.items()):
        if first8 or depleted:
            continue
        gaps = [c["data_start"] - max(c["producer"], c["header_start"]) for c in rows]
        print(name, depth, peer, len(rows), round(median(gaps)/1000, 2), "µs")
PY
```
