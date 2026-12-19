# Can a split reply still be joined at admission?

This disabled diagnostic covers native gRPC responses backed by one complete segment. It observes ordinary DATA handoffs. It never waits for a larger grant, joins buffers, changes credits or holds a new Bytes owner. Use this for copy attribution only. Instrumentation changes scheduling and storage costs.

## Results

| Mode | Carry bytes | Matched payload bytes | Share of carry, median (range) | Whole-write carry | Tonic carry |
| --- | ---: | ---: | ---: | ---: | ---: |
| Zeros | 106,109,260 | 55,184,680 | 51.86% (35.59–64.42%) | 1,507,420 | 1,114,180 |
| Verified noise | 119,348,345 | 64,163,660 | 51.43% (40.96–66.39%) | 1,572,960 | 1,572,960 |

Each column is a median across six blocks. Shares use within-block ratios. See [rejoin.csv](rejoin.csv) for all twelve probe populations, capture/{zero,noise}/samples.csv for all 36 fixed-client populations, and capture/summary.txt for checks and ranges. No process failed, no invalid tickets occurred, and the cgroup CPU throttle count stayed constant within each capture. The 34 filtered tests passed, including receipt invalidation and HTTP/2 reset and deadline tests.

The exact pending prefix survived for 2,576 of 4,953 split writes on zeros and 3,028 of 5,620 on noise. In the remaining cases the queue was already empty (1,734 and 1,490) or a third part was needed (643 and 1,102). Subtracting the matching bytes within each block still leaves a median 53,349,560 bytes for each mode under these fixed observations. Joining just this pair could address a substantial fraction of client copies. Its effect on actual traffic, CPU, first response, scheduling and throughput remains unmeasured.

## Method

The patch is c323c94db42cd1a971805d502c9decf69c103453 against 46b439dd8e0ed517ad5eff0fcb55bb046371b013. The copy-counts build assigns a fresh integer ticket when a single segment containing one complete gRPC envelope first splits. This excludes multi-message batches and generic send_bytes calls. The ticket stays in the writer future across any capacity wait. A one-shot thread-local value transmits it only during each synchronous queue submission.

At DATA acceptance the probe verifies the exact start address and length of the admitted prefix, then the contiguous address and length of the next part. The stream deque stores the ticket on that specific tail. Any other append or removal of that slot clears the ticket, including a pop followed by requeue. The dequeue test uses identical input addresses from different logical sends and checks that a recycled slot does not qualify. There is no extra allocation per submission or comparison across raw pointer lifetimes. Only integer addresses are compared while the original backing remains live.

The second part of a two-part send qualifies only if the first part still occupies that stream's tail with the same ticket when the second is actually inserted. A partial, requeued or different tail is ineligible. If a prefix was popped but could be requeued untouched, the probe conservatively misses that opportunity.

- `split_messages` counts the first accepted pieces of eligible shapes.
- `over_queue_cap` counts messages larger than the smaller of the configured write cap and current connection queue limit.
- `more_than_two_parts` counts messages whose second admission still leaves a tail.
- `header_only` counts two-part writes whose first admission contains at most the gRPC header.
- `matching_prefix` counts two-part writes with the exact intact tail ticket. `matching_payload_bytes` sums their sizes excluding the five-byte gRPC header.
- `empty_queue` means the prefix has already left the queue.
- `different_tail` counts occupied queues without the exact matching ticket. It includes popped and requeued tails.
- `invalid_ticket` is a tag, address or length failure and invalidates the run.

The seven outcome checks exclude errors and unfinished writes. For a successful capture the first six categories after `split_messages` sum to it, counting the match only once. The analyzer also checks traffic coverage and enforces zero native observations from the Tonic control. The server prints one REJOIN record at process teardown when PBRS_REJOIN_COUNTS is set.

Even a matching queue tail may later split when the HTTP/2 driver applies peer frame and window limits. Matched payload bytes are an upper bound for this particular two-part opportunity in this workload. They do not measure real savings or RPC speed.

## Replay

To check the [recorded runs](capture.tar.gz) from this directory, extract
the per-process reports, server counters and sample tables together.

```sh
out=$(mktemp -d)
tar xzf capture.tar.gz -C "$out"
python3 -B analyze.py "$out/capture" | diff - "$out/capture/summary.txt"
cmp rejoin.csv "$out/capture/rejoin.csv"
```

Use a Linux host with CPUs 1–4 available. The script serializes each block group with the specified lock. Keep three source checkouts and target directories. The current benchmark driver takes the diagnostic native server and the Tonic control from the same executable. The fixed native copy client is 8b9cd665556cab53712d79c20551779702a84075. The server labeled before is the disabled 51195f6bc9f89a65cef46977403b021110c4ce53 whole-write control. Source and binary pins are in the commands below and `capture/binaries.sha256`.

Run from a clean repository with `probe` set to the absolute path containing rejoin.patch, replay.sh and analyze.py. Use a new directory for every capture.

```sh
set -eu
d=$(mktemp -d)
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
export BENCH_LOCK="$d/bench.lock"
git worktree add --detach "$d/server" 46b439dd8e0ed517ad5eff0fcb55bb046371b013
git worktree add --detach "$d/fixed" 8b9cd665556cab53712d79c20551779702a84075
git worktree add --detach "$d/whole" 51195f6bc9f89a65cef46977403b021110c4ce53
git -C "$d/server" apply "$probe/rejoin.patch"
for side in server fixed whole
do
    features=--features=copy-counts
    if [ "$side" = whole ]; then features=; fi
    flock -s "$BENCH_LOCK" cargo build --locked --release --bin rpc-bench $features \
      --manifest-path "$d/$side/rpc-bench/Cargo.toml" --target-dir "$d/$side-target"
done
cd "$d/server"
flock -s "$BENCH_LOCK" cargo test --locked -p pbrs-grpc --lib --features copy-counts -- \
    rejoin copy_counts transport::h2:: --test-threads=1
bash "$probe/replay.sh" "$d/server-target/release/rpc-bench" "$d/fixed-target/release/rpc-bench" \
    "$d/whole-target/release/rpc-bench" "$d/results"
python3 -B "$probe/analyze.py" "$d/results"
```

Each cell sends 36 RPCs × 64 replies × 131,072 payload bytes, or 301,989,888 application bytes. The serialized message is 131,080 bytes and the gRPC envelope adds five. Both native and Hyper server configurations use 400 KiB per stream. Three full framed replies leave 16,345 bytes in a previously empty native queue if nothing drains. HTTP/2 still controls how much actually sends. The six blocks alternate endpoint order and swap CPU groups after two blocks. The two payload modes use length-checked zero data and fully verified deterministic noise.
