# Fixed Tonic client, independent server changes

[Cases](cases.md) · [Run summaries](samples.jsonl.gz) · [Driver and report](matrix.py) · [Build and replay](replay.sh) · [Source trees](trees.txt)

The [baseline](https://github.com/mingley/pure-protobuf/commit/44a9faae56fb6ea95b30c313eb685698d9f66859)
contains the HTTP/2 response and control frame fixes. The four
[patches](README.md) apply separately to that revision. In particular
`spacing` includes `readers`. Neither includes `accept` or `trailers`.

## What runs

Local dev-loop, one Linux x86-64 host with an AMD EPYC 9V74 and four
CPUs of quota. Rust 1.100.0, locked release builds with thin LTO and
one codegen unit. All eight arms use the exact same Tonic 0.14.6 client
and Prost 0.14.4 codec from the base executable. The base executable
also serves `base`, `repeat`, `tonic` and `tonic2`. The two Tonic
arms are identical, as are the two native controls. The generated case
uses the native pbrs codec on the native servers only. Every other
case uses Prost at both ends.

The [ten workloads](../registration-20261220/README.md#fixed-peer-experiment)
use the same sizes, caps, reply gaps, rates, full-body checks and CPU
masks as the client test. Start fresh processes for every arm. Use
one loopback connection, two Tokio workers per process, eight warmups
and 1.25 s of measured load, including any additional drain time in
the throughput denominator. Swap the CPU pairs each block. Each group
of eight runs holds the exclusive benchmark lock. Shuffle cases in
each block, rotating the starting arm and order so each variant
appears once per position and immediately follows each other variant
once across the eight blocks. This is a short local comparison.
Host scheduling can still dominate a window.

Count every offer as a success, a failed RPC or a client admission
overflow. The driver checks these identities and all error counts
before computing ratios. Completion latency includes errors. A call
that saw a first response can still fail later. A client queue drop
has no completed latency. Interpret a scheduled window only if every
offer succeeded and maximum scheduling lag stayed within 10% of median
latency. Report all windows, including ones that missed either condition.
The server CPU estimate uses Linux process ticks from readiness through
client exit. Client CPU includes startup. Both include warmup and divide
by measured successes. RSS is the server high-water mark.

## Separate diagnostics

The [preflight](preflight.json.gz) stores two unscored series. The
original comparison used the acceptance trial as `after` at 0.2 s and
1.25 s. At 1.25 s the original server lost 3,062 and 2,170 dispatched
calls. The acceptance trial lost 1,832. The second series tested
`readers` as `after` for two more 1.25 s groups on opposite placements.
It lost 0 and 430 calls. Some generators fell behind by more than
100 ms. An earlier short launch stopped on the first unexpected failed
dispatch. The follow-up retained all counts and error strings. None of
these runs enter the main comparison.

The [unscored CPU profiles](accept-profiles.json.gz) cover the
acceptance trial only. A fixed Tonic client ran the empty, unary and
stream workloads for 1.6 s with the same warmup. The server used
[gperftools](https://github.com/gperftools/gperftools/commit/94fb7079614bcefff23be52b4988c2381a9c31bc)
at 500 Hz with libgcc unwinding. The six profiles have 130–463 samples
each. Their folded stacks and timings cannot isolate one lock operation.
The [independent counters](work.txt) measure that directly.

## Replay

Run from the repository root on a Linux machine with CPUs 0–3 available.
The build needs Git, gzip, Rust, protoc and Python 3.10 or later. Use
a fresh absolute path for the scratch directory. The build script
checks the entire `pbrs-grpc` tree against the recorded Git object IDs.
Set `PBRS_BENCH_LOCK` to a common path if sharing the host.

```bash
set -eu
d=docs/evidence/server-readers-20261222
python3 -B "$d/matrix.py" "$d/samples.jsonl.gz" | cmp - "$d/cases.md"
out=$(mktemp -d)/server
bash "$d/replay.sh" "$out"
```

To repeat the diagnostic counts, use the same scratch directory
after the timed runs. The instrumentation is test-only. The timed
binaries do not include it.

```bash
export CARGO_TARGET_DIR="$out/check" CARGO_INCREMENTAL=0
for role in base accept trailers; do
  if [[ $role != trailers ]]; then
    gzip -dc "$d/accept-count.patch.gz" | git -C "$out/$role" apply
    (cd "$out/$role" && cargo test --locked -p pbrs-grpc --lib queued_accept_shared_lock_count -- --nocapture --test-threads=1)
    gzip -dc "$d/accept-count.patch.gz" | git -C "$out/$role" apply --reverse
  fi
  if [[ $role != accept ]]; then
    gzip -dc "$d/trailer-count.patch.gz" | git -C "$out/$role" apply
    (cd "$out/$role" && cargo test --locked -p pbrs-grpc --lib queued_ok_trailer_count -- --nocapture --test-threads=1)
    gzip -dc "$d/trailer-count.patch.gz" | git -C "$out/$role" apply --reverse
  fi
done
```

## Regression checks

To reproduce the two [failing tests](red.txt) separately, apply
[burst-test.patch.gz](burst-test.patch.gz) to the base checkout and
[delayed-test.patch.gz](delayed-test.patch.gz) to the readers checkout
after the timings. The first adds active and unread cases. The second
holds reads until seven accepts. Run the following in each checkout.

```bash
cargo test --locked -p pbrs-grpc --lib server_request_burst -- --test-threads=1
```

The unchanged tests also run against the respective fixes in
`readers` and `spacing` with `cargo test --locked -p pbrs-grpc --lib`.
The acceptance run included `--test hostile --test message_size
--test resource_bounds --test rpc --test serving` with the library.
Run with `RUST_TEST_THREADS=1`.

## Separating the DATA budget from flow control

[216 windows](budgets.md) · [Summaries](budgets.jsonl.gz) · [Single calls](request.txt) · [Driver](budgets.py) · [Replay](budgets.sh)

Both servers allow 256 streams, with an 8 MiB stream window and a
16 MiB connection window. These settings [match](../../../rpc-bench/src/process.rs).
The two stacks place different limits on queued short DATA frames.

* The [native server](../../../pbrs-grpc/src/config.rs) uses 25,600 units.
* The [locked Tonic stack](../../../rpc-bench/Cargo.lock) uses Tonic 0.14.6,
  Hyper 1.11.0 and h2 0.4.19. The [h2 builder](https://github.com/hyperium/h2/blob/d57d1b852fec9dda6d42d3454502006d52104da8/src/server.rs#L1536-L1539)
  passes the target connection window to its [automatic calculation](https://github.com/hyperium/h2/blob/d57d1b852fec9dda6d42d3454502006d52104da8/src/proto/connection.rs#L95-L105).
  Half the window exceeds the 25,600 minimum, giving 8,388,608 units.

The unit is an accounting charge. No buffer of that size is reserved.
For a non-final, nonempty DATA payload shorter than 256 bytes, the
[charge](https://github.com/hyperium/h2/blob/d57d1b852fec9dda6d42d3454502006d52104da8/src/proto/streams/counts.rs#L98-L126)
is 256 minus the length. Consuming the frame restores the units.

The delayed and overload requests carry zero application payload but
ask for two 64-byte replies. Each `ResponseParameters` costs four
protobuf bytes, so the five-byte prefix brings the request to 13 bytes.
Tonic sends a non-final frame and a separate end of stream. Native ends
the stream on the unsplit payload. The [single-call check](request.py)
uses a fresh native server for each budget. Tonic failed at
0 and 242 units and succeeded at 243. Native succeeded at all three.
A transport error alone does not identify the cause. The boundary
matches the charge calculated from the request shape.

At 243 units per request, 105 fit before any read and the 106th
exceeds the native default. The five-byte regression fixture has
a different threshold. Neither threshold alone predicts how quickly
handlers run or how much memory a connection will use.

### Paired comparisons

Use one [optimized executable](https://github.com/mingley/pure-protobuf/commit/9683cad9a272d0b605d0118d0d650715940e73b7)
for both sides and Prost 0.14.4 throughout. Hold the client fixed
within each group. `base` and `repeat` use native defaults. `limit`
allows 65,536 units, enough for one short frame on each of 256
streams. `matched` uses 8,388,608. The driver checks each explicit
setting on the server's READY line. `tonic` and `tonic2` repeat the
unchanged Tonic server. No production defaults change.

As in the eight-arm trial, use two workers per process, swap CPU
pairs on alternate blocks and hold the benchmark lock across the
group. Each of six blocks places the arms in a different order, with
each position and immediate predecessor balanced across blocks. Each
window uses a fresh connection, eight warmup RPCs and a 1.25 s load
interval. The two 10 ms reply-gap cases run with each client. Compare
within each client. Stream and constant are lower-pressure checks
with the Tonic client. Cross-study differences also include changes
to the executable and run time.

```bash
d=docs/evidence/server-readers-20261222
python3 -B "$d/budgets.py" "$d/budgets.jsonl.gz" | cmp - "$d/budgets.md"
bash "$d/budgets.sh" "$(mktemp -d)/budget"
```
