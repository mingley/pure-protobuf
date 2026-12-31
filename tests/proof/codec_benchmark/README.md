# Compare owned codec work

This small diagnostic compares generated pbrs messages with Prost 0.14.4 on
one schema. Both codecs parse the same borrowed byte slice into an owned
result and drop that result inside the measured loop.

The default uses lazy nested fields. Add `--features owned-messages` when
building to select the public `Config::owned_message_fields(true)` profile.
For the instrumented build, use `--features owned-messages,allocations`.
Keep separate binary copies for each profile; the JSON records its selection.
The owned profile constructs children during parsing and keeps smaller size
caches. The lazy profile can reuse original nested wire bytes when encoding.

`parse_owned` measures parsing alone. pbrs can defer nested materialization.
`read_all` also visits every populated field, nested descendant and payload
byte. Read those rows separately. Neither operation measures RPC performance.

Build two binaries so allocation counters do not affect CPU measurements:

```sh
mkdir -p work/codec-proof
codec_run=$(mktemp -d "$PWD/work/codec-proof/run.XXXXXX")
codec_target=${CARGO_TARGET_DIR:-"$PWD/tests/proof/codec_benchmark/target"}
CARGO_TARGET_DIR="$codec_target" cargo build --locked --release --manifest-path tests/proof/codec_benchmark/Cargo.toml
cp "$codec_target/release/pbrs-codec-proof" "$codec_run/shipping"
CARGO_TARGET_DIR="$codec_target" cargo build --locked --release --features allocations --manifest-path tests/proof/codec_benchmark/Cargo.toml
cp "$codec_target/release/pbrs-codec-proof" "$codec_run/allocations"
python3 tests/proof/codec_benchmark/measure.py \
  --shipping "$codec_run/shipping" \
  --allocations "$codec_run/allocations" \
  --output "$codec_run/results"
```

The benchmark is a standalone Cargo workspace, so its default target directory
is `tests/proof/codec_benchmark/target`. The commands use that directory unless
`CARGO_TARGET_DIR` is already set.
Each run gets a new directory, so its binaries and results remain together.
`protoc` and a stable Rust toolchain must be on `PATH`. Keep the source fixed
while building both binaries, and save its revision and file hashes with the
results.

The driver saves the randomized plan before running five paired processes
per case and operation. Each process records three samples. Both backends
must pass semantic round trips and the same byte-exhaustive checksum. A
fixed map-entry wire order gives every process the same input fingerprint.
The default run covers eight fixtures.

Pass `--packed` to `measure.py` to compare 256 values of each of `int64`,
`uint64`, `sint32` and `sint64`. This also measures `round_trip`, which
parses and writes a fresh output vector without reading the fields first.
Both generated codecs must reproduce the fixture bytes before timing starts.
Use `read_all` to include decoding every element.

Use `--shuffled` to vary the order of integer widths on every operation.
The driver cycles through 128 deterministic permutations of each fixture.
It checks both decoders against every input and both encoders against the
original bytes before timing. Each sample covers complete cycles. The byte
count is per message and the fingerprint covers the whole cycle in order.
The 8- and 16-value signed and unsigned 32-bit runs cover 22–54 payload bytes.
`wide` mixes unsigned values occupying 1, 2, 3, 5, 6, 7, 8 and 9 bytes.
The 256-value ramps use the same values as `--packed`.

Add `--before <cpu-binary> <allocation-binary>` to include an earlier pbrs
build in each randomized group. Use the same driver for both builds.
`samples.csv` joins each process's CPU and elapsed totals with the separate
allocation measurements. [Reproduce the published comparison](../../../docs/benchmarks/running.md#message-codecs).

[records.proto](records.proto) adds large fixed-width fields and lists of byte
strings, pages and orders. [peer.c](peer.c) runs the same cases on C upb. The
[native record comparison](../../../docs/evidence/native-records-20261231/)
builds both and pairs them with Prost.

To exercise a short string in a generated RPC message, run
`"$codec_run/shipping" rpc_sparse_path pbrs parse_owned 250000 3`.
The [short-string comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/inline-string-cpu-20261207/README.md)
includes the 3-, 9-, 23- and 24-byte controls and the paired baseline runner.

CPU time uses Linux `CLOCK_PROCESS_CPUTIME_ID`; the driver pins all probes to
one permitted CPU. The separate allocation build counts successful Rust
allocation and reallocation requests and requested bytes. It does not measure
RSS, peak memory, retained memory, instructions or kernel copies.

The summary retains every paired ratio, allocation result and percentile
bootstrap interval. Ratios above one mean pbrs used more process CPU. A run
on a shared host remains a diagnostic even if its interval excludes one.
World rankings require broader peers, workloads and controlled hosts.

## Check a map edit against Prost

A one-byte change can make a message grow by two bytes. When a string
map entry grows from 127 to 128 bytes, the prefix carrying its length
grows too. The [output test](tests/output.rs) checks growth and
shrinkage at that boundary and at 16,383 bytes. It warms the generated
`Rpc` size cache, changes the value, then appends to a buffer that
already contains two bytes. Both the prefix and the new message must
match exactly.

Run either binding profile from the repository root.

```sh
manifest=tests/proof/codec_benchmark/Cargo.toml
cargo test --locked --manifest-path "$manifest" --test output
cargo test --locked --manifest-path "$manifest" --features owned-messages --test output
```

For multiple headers, compare decoded messages. Prost's default map
can emit the same entries in a different order. The second test starts
with zero, one, four or sixteen headers and checks that edits to one
key leave the other headers and neighboring fields intact. It also
checks the buffer capacity and the length of the appended message.
Run the [ordered-map check](../../../docs/evidence/string-map-output-20261214/ordered.sh)
to repeat both profiles with `Config::btree_map` on both generators.

```sh
bash docs/evidence/string-map-output-20261214/ordered.sh
```

### When should you compare exact map bytes?

Use decoded equality when entry order is free to change. To test a
wire guarantee, also check the bytes. The generated output tests above
cover three cases that a decoded comparison alone can miss.

- In the default `Headers.h` map, two entries can share a key.
  Lookup returns the last value and `len()` reports one key, while
  the writer keeps both stored pairs in order.
- An empty `Rpc.headers` entry still creates an empty key and value.
  pbrs writes both fields explicitly. See the [default-entry decision](../../../docs/decisions/map-entry-wire-parity.md)
  before changing that behavior.
- A key or a value can cross a length boundary independently of the
  surrounding entry. The tests assemble one or two entries in sorted
  order and check both sides of 128 and 16,384 bytes against Prost.
