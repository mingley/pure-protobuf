# Run the benchmarks

Check the published numbers in two minutes with Python alone, or rebuild every
peer and measure again on your own Linux machine.

**On this page:** [Check the published numbers](#check-the-published-numbers) · [Print every case](#print-every-case) · [Measure one result](#measure-one-result) · [Measure everything](#prepare-a-rerun) · [Google kernel](#google-wire-kernel) · [Messages](#message-codecs) · [gRPC](#grpc)

<a id="inspect-the-published-data"></a>

## Check the published numbers

You need Python 3.11 or newer and nothing else. From the repository root:

```sh
python3 docs/benchmarks/charts.py --check
```

The script reads the raw samples in [docs/evidence](../evidence/README.md),
recomputes each ratio within its block, and compares the result with every
[chart and summary table](README.md). It fails if one of them differs. Run it
without `--check` to redraw them after new samples are committed.

## Print every case

These commands print the full tables from the same samples. Omit `--cases` to
count wins by operation instead.

```sh
data=docs/evidence
# Messages against Prost and C upb
python3 "$data/native-records-20261231/compare.py" table "$data/native-nested-20261231/samples.csv"
for suite in packed shuffled; do
  python3 bench/tables.py "$suite" "$data/packed-windows-20261231/$suite.csv" --blocks 8 --cases
done
# Google kernel against C upb
python3 bench/tables.py kernel "$data/kernel-newer-upb-20261231/kernel.csv.gz" --cases
python3 bench/tables.py kernel-corpus "$data/kernel-newer-upb-20261231/corpus.csv.gz" --cases
# gRPC against Tonic
for codec in prost pbrs; do
  python3 bench/tables.py rpc "$data/scheduling-20261219/readers/$codec.csv" --blocks 6
done
python3 -B "$data/slot-order-20261231/run.py" "$data/slot-order-20261231/ahead.jsonl.gz"
```

In the packed and kernel tables, `before` or `base` is the previous pbrs
revision.

### Print older studies

```sh
data=docs/evidence/upload-20261219
rpc=docs/evidence/scheduling-20261219
python3 "$data/report.py" "$data/scheduled.csv" "$rpc/endpoints/long.csv"
python3 -B "$data/cpu/report.py" "$data/cpu/control.csv"
python3 -B "$data/cpu/report.py" "$data/cpu/workers.csv" --vary-client-workers
for codec in prost pbrs; do
  python3 bench/tables.py rpc "$rpc/endpoints/$codec.csv" --blocks 6
  python3 -B "$rpc/rates.py" "$rpc/endpoints/$codec.csv"
done
```

<a id="print-the-december-19-kernel-tables"></a>

The December 19 kernel study has 280 cases. The current script expects 310, so
print it with the script from that time:

```sh
old=$(mktemp -d)
samples="$PWD/docs/evidence/upload-20261219/kernel.csv.gz"
git worktree add --detach "$old" c4f2906e270295a12976adabf4804ce0e37eb77d
(cd "$old" && python3 bench/tables.py kernel "$samples" --cases)
```

The [data index](../evidence/upload-20261219) includes counter runs and
previous trials. The [earlier replay](https://github.com/mingley/pure-protobuf/blob/94a5e8b813bac9bb33f4ffdcc0e353599e367a85/docs/benchmarks/running.md)
covers longer fixed-peer streams, fragmentation and overload.

## Measure one result

Compare unary calls on this checkout with Tonic. You need Linux, a Rust
toolchain, `protoc` and four CPUs. The build takes a few minutes and the run
about 15 seconds.

```sh
cargo build --locked --release --manifest-path rpc-bench/Cargo.toml --target-dir /tmp/rpc
python3 bench/rpc.py /tmp/rpc/release/rpc-bench /tmp/unary --replies 1 --cpus 0,1 2,3 --warmup-rpcs 8
python3 bench/tables.py rpc /tmp/unary/samples.csv --replies 1 --current-only
```

The output directory must not exist yet. The last command prints three tables.
**Pair** compares both ends, and **Client** and **Server** change one end. Use
`--replies 128` for a long stream, or `--uploads 8` for uploads, in both Python
commands.

## Prepare a rerun

A full rebuild takes much longer. Use a clean clone with Git history, Python
3.11+, Rust 1.100, GCC 14, CMake and `protoc` 35.1 on Linux, and run the
commands in Bash from the repository root. Keep the machine idle. Use one core
for message tests and two disjoint CPU sets for gRPC.

```sh
run=$(mktemp -d)
core=3
data=docs/evidence/upload-20261219
base=94a5e8b813bac9bb33f4ffdcc0e353599e367a85
current=41c2c2a19764dc5e10869b199115161df9f9e970
stock=d8cc6f77c91c7b6f93bbe11356d5a727e0c28da2
credit=445189af47e142f94c22d4ab99df0e0ca28bec60
scheduled=8d143e42eecc06889c7a6dbcf983b0f4760135c4
git cat-file -e "$base^{commit}" || git fetch origin "$base"
```

## Google wire kernel

The [driver](../../bench/kernel.sh) uses the same schema and benchmark
source for both Rust kernels, adapting each with its own proxy hooks.
It also builds Google Rust upb, C upb from that crate and the pinned
v35.1 C upb FASTTABLE decoder. Both C builds use `-O3 -DNDEBUG`.

```sh
git worktree add --detach "$run/wire" 3d7b081a2875b8d0c5a945ed710df6961032a6d3
(cd "$run/wire" && BUILD_ONLY=1 bash bench/kernel.sh "$run/kernel" "$base")
taskset -c "$core" python3 bench/kernel/compare.py "$run/kernel"
python3 bench/tables.py kernel "$run/kernel/raw.csv"
python3 "$data/held.py" "$run/kernel" > "$run/held.csv"
```

### Add the strongest C builds

Newer upb releases have a faster parser, which needs clang 22. Set `CLANG` to
the path of one, or to `ziglang` to download it into the output directory
(x86-64 Linux, 100 MB). The [script](../../bench/kernel/peers.sh) then builds
upb 35.1, 36.2 and a pinned `main` commit with `-O3 -flto`. An older clang
builds only 35.1.

```sh
CLANG=ziglang BUILD_ONLY=1 bash bench/kernel.sh "$run/strongest"
taskset -c "$core" python3 bench/kernel/compare.py "$run/strongest"
python3 bench/tables.py kernel "$run/strongest/raw.csv"
python3 bench/tables.py kernel-corpus "$run/strongest/corpus.csv"
```

The tables pick **the best C build for each case**: the one with the lowest
median time there. The ratio is still a median within blocks.

### How the cases work

Each process warms up 16 batches and times 256 more, including destruction.
Divide `cpu_ns` by `256 × batch`. Batch percentiles cover the whole batch.
Each build gets each position twice in ten blocks. Divide allocation counts
in `alloc.csv` by `batch`. The C counts cover arena requests. The Rust
allocator cannot observe Google's C arena. In a separate process, `held.py`
reports net live allocations for the same messages at parse, after
requesting mutable access and after dropping them. The owner vector
is allocated before the first snapshot. The driver checks two identical
runs and a return to the warm baseline. It excludes allocator slack
and cached pages.

Batch `parse_edit` replaces the first bytes value with the empty string,
including an already empty value on `empty1024`. Drivers check the edited
serialization before timing. `scan` visits every payload byte on a reused
message. For mixed records, `read` visits one selected field, `eq` compares
materialized messages, `view` compares fresh messages and `forward` parses
and serializes in one iteration. `tree` requests mutable access and then
reads a nested field. pbrs decodes only that part, while upb has decoded
everything by then. `edit` parses,
changes one field and serializes. `edit_child` does the same inside a child,
or appends to the repeated group of GoogleMessage2. `edit_all` sets up to
nine fields and changes every child and list except the maps of the gRPC
request, so little of the message can stay in its original bytes.

The `corpus` cases use 1,000 different messages, made from each fixture by
dropping fields and changing numbers and lengths. `varied` parses and drops
each message, and `varied_edit` also makes the changes of `edit_all` and
serializes. `live` parses all of them before it drops the first. `build` makes
a gRPC response from values held elsewhere and serializes it. `held.csv` has
the bytes that malloc gave out for each live message, after parsing and after
the same changes.

For [repeated byte edits](experiments.md#repeated-byte-edits), use the
[promotion](../evidence/kernel-short-owners/sparse/promotion/) and
[page](../evidence/kernel-short-owners/sparse/pages/) replay instructions.
Both include allocator traces and separate transfer and disposal checks.

## Message codecs

Build the [fixture driver](../../tests/proof/codec_benchmark/README.md)
at cd51c093 and c566e8b2. The [script](../evidence/packed-windows-20261231/replay.sh)
builds separate timing and allocation binaries for each and runs eight
blocks on one CPU.

```sh
CORE="$core" bash docs/evidence/packed-windows-20261231/replay.sh
```

Compare strings, bytes, nesting, records and large fixed-width fields with
Prost and two builds of C upb. This also needs CMake and the
protobuf checkout from `scripts/fetch-protobuf.sh`.

```sh
bash docs/evidence/native-records-20261231/replay.sh c67513d3 1de0192f
```

Every shuffled sample cycles through 128 deterministic permutations of
one set of values. Compare builds within a case. Cycling through messages
also changes the input footprint.

The [short packed read trial](../evidence/scheduling-20261219/packed/first/#checks-and-reproduction)
includes width and repeat-read controls. The [clone trial](../evidence/kernel-short-owners/)
uses the same generated inputs with two allocators and a direct C comparison.
The [allocation replay](../evidence/kernel-short-owners/allocator/) isolates
allocator CPU. The [sparse edit experiment](../evidence/kernel-short-owners/sparse/owned/)
adds controls for the first three replacements.

## gRPC

For the current [client reader comparison](../evidence/scheduling-20261219/readers/),
run `bash docs/evidence/scheduling-20261219/readers/replay.sh` from
the repository root on an idle Linux host. It builds eb064ec5 and
9561e101, runs fixed-peer load first, then checks both codec matrices
and the [longer uploads](../evidence/scheduling-20261219/readers/uploads.md).
To isolate one upload length, pass `--uploads 8` or `--uploads 128` to
both `bench/rpc.py` and `bench/tables.py rpc`. Each keeps all endpoint
combinations for that length.
Set `SERVER_CPUS` and `CLIENT_CPUS` to equal, disjoint CPU lists.
The [worker study](../evidence/scheduling-20261219/readers/workers/#replay)
reuses those builds with a fixed Tonic server. The separate
[admission trial](../evidence/scheduling-20261219/readers/probes/#replay)
rebuilds a disabled patch and runs a deterministic overtake test.
Pass `challenge` to the [same script](../evidence/scheduling-20261219/readers/ordered/replay.sh)
to reproduce the [last-slot trial](../evidence/scheduling-20261219/readers/challenge/).
The [submission tests](../evidence/scheduling-20261219/readers/submission/#verification)
check order and cancellation on a dedicated HTTP/2 sender.
The [dispatcher replay](../evidence/scheduling-20261219/dispatcher/#verification-and-replay)
runs constant arrivals, ready tasks and a single-threaded clock control.
For incomplete DATA, the [buffer replay](../evidence/scheduling-20261219/rollover/#replay)
runs isolated decoder cycles and matched-load, fixed-peer comparisons.

### Read streaming results

One call finishes when the client receives the last reply and status.
Multiply RPC/s by replies per call to compare message rates. Compare
throughput within the same block. Fix the opposite endpoint for a
single-endpoint comparison.

The RPC tables show median RPC/s. Each comparison cell gives the median
of within-block rate ratios and the number of blocks pbrs won. Ties do
not count as wins. The CPU and latency columns show pbrs first and
Tonic second. CPU covers the endpoint being compared, or both for the
pair. The p99 columns require at least 10,000 calls per block.

Change the CPU numbers together. The script reverses order on
alternate blocks and swaps CPU sets after each pair. `--check-runs` needs
the local process logs. Omit it to check downloaded CSVs. Client CPU includes
process startup. Both endpoints include warmup in CPU totals. The RPC driver
stops at the first missing or unsuccessful call. The offered-load script
records these failures and omits their latency percentiles. A short block of
36 calls can show copying and throughput variation but cannot establish p99.
For allocation diagnostics use separate `allocation-counts` binaries with
`--allocations`. The script subtracts each endpoint's startup cost using
two call counts. Requested bytes measure allocation traffic. Measuring
retained memory requires a separate heap profile.

### Earlier transport runs

The [loopback driver](../../bench/rpc.py) uses separate endpoint processes.
Release builds omit allocation and copy counters. The extra drivers
keep a peer fixed through longer runs and trace scheduled admissions.
The [connection study](../evidence/scheduling-20261219/README.md#replaying-the-transport-comparisons)
includes separate build pins for one and four connections, two client
trials and an untimed check of socket counts.

```sh
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
build_rpc() {
  local src="$run/src-$2" target="$run/target-$2"
  git worktree add --detach "$src" "$1"
  cargo build --locked --release --manifest-path "$src/rpc-bench/Cargo.toml" \
    --target-dir "$target" "${@:3}"
  cp "$target/release/rpc-bench" "$run/$2"
}
build_rpc "$stock" stock-rpc
build_rpc "$credit" credit-rpc
for codec in prost pbrs; do
  python3 bench/rpc.py "$run/credit-rpc" "$run/$codec" --before "$run/stock-rpc" \
    --cpus 1,2 3,4 --blocks 6 --warmup-rpcs 8 --native-codec "$codec"
  python3 bench/tables.py rpc "$run/$codec/samples.csv" --blocks 6 --check-runs
done
drivers=docs/evidence/kernel-rpc-20261219
python3 "$drivers/factorial.py" "$run/stock-rpc" "$run/credit-rpc" "$run/factorial" --cpus 1,2 3,4
python3 "$data/report.py" "$run/factorial/samples.csv"
# Earlier worker and offered-load studies use different source pins.
build_rpc "$base" before-rpc
build_rpc "$current" current-rpc
python3 -B "$data/cpu/repeat.py" "$run/before-rpc" "$run/current-rpc" "$run/control"
python3 -B "$data/cpu/report.py" "$run/control/samples.csv"
python3 -B "$data/cpu/repeat.py" "$run/before-rpc" "$run/current-rpc" "$run/workers" --vary-client-workers
python3 -B "$data/cpu/report.py" "$run/workers/samples.csv" --vary-client-workers
build_rpc "$scheduled" scheduled-rpc
python3 "$drivers/admission.py" "$run/scheduled-rpc" "$run/admission" \
  --server "$run/before-rpc" --trace-overflow --cpus 1,2 3,4 --blocks 6
python3 "$data/holders.py" "$run/admission"
python3 "$data/scheduled.py" "$run/before-rpc" "$run/scheduled-rpc" "$run/untraced" --cpus 1,2 3,4
python3 "$data/report.py" "$run/untraced/scheduled.csv"
```

The [client CPU controls](../evidence/upload-20261219/cpu) use a fixed
94a5e8b8 server and Linux cgroup v2 CPU counters. Pass two disjoint pairs
with `--cpus` if CPUs 1 through 4 are unavailable.

The traced runs keep both servers at 94a5e8b8 and include two slow
controls with a 10 ms gap between replies. The untraced driver freezes
Tonic at 94a5e8b8 and tries all nine endpoint combinations at both
rates. Each rate gets six blocks, three with each CPU placement.
Reversing the rate order coincides with swapping CPU masks, so
compare endpoints within the same rate. Every offer counts. The
[generator lag limit](../benchmark-contract.md)
applies even when all calls complete.

The [response registration replay](../evidence/registration-20261220/README.md#reproduce)
runs a fixed Tonic server, two identical native client controls, the
modified native client and Tonic. It checks every offer and retains
queue overflows. Run `python3 -B docs/evidence/registration-20261220/report.py`
to regenerate the tables from the archive.

## Next steps

- [Results at a glance](README.md)
- [Rules for a qualified performance claim](../benchmark-contract.md)
- [Profile your own workload](../profiling.md)
