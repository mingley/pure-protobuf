# Runtime reflection on a 12-byte Person

The candidate native `DynamicMessage` took 397 ns for a complete parse, one string edit and fresh output encoding, versus 770 ns for `prost-reflect`. Reading an existing string after parsing took 317 ns and 303 ns, respectively. The same small message and descriptor were used in every block.

| Operation | pbrs, median ns/op | prost-reflect, median ns/op | Paired median of peer/native time | Blocks with lower native time |
|---|---:|---:|---:|---:|
| First descriptor pool load and drop in a new process | 68,112 | 611,257 | 8.28 | 6/6 |
| Repeated public load and drop of identical descriptor bytes | 384 | 15,667 | 41.43 | 6/6 |
| Parse into an owned message and read name bytes | 317 | 303 | 0.95 | 1/6 |
| Parse into an owned message, set name and encode to a new vector | 397 | 770 | 1.93 | 6/6 |

Each median uses six separate process observations. A block time is elapsed nanoseconds divided by iterations. The paired ratio uses the two observations from each block. [All 48 raw cells](cells.csv) · [Benchmark source](src/main.rs) · [Pair order](run.py)

## What the operations include

Both peers receive the same `&[u8]` and construct an owned dynamic message per operation. The parse cells reuse their own pool and message descriptor, resolve the field name once, and clone the required descriptor handles per call. Reads borrow the stored string bytes. Each edit allocates the replacement string and a fresh output vector. Both paths drop the message and any output in the timed loop. The process reads the descriptor file outside the timer. [Candidate native dynamic API](https://github.com/mingley/pure-protobuf/blob/9b3b3377510308e7a9838d18788765a36aaaaf6b/src/dynamic.rs)

The correctness check covers a known ID, name, explicitly present empty optional email and unknown varint field 100 containing 41. Both peers reproduce the exact bytes on parse and encode, change the name from `old` to `Ada`, and read the other peer’s edited bytes. Clearing the optional field removes its tag in both encodings and retains the unknown field. This check runs before the timed campaign and again before every warmed cell.

The native public pool loader caches previously parsed descriptor sets by their bytes. Its repeated-load row therefore compares a cache hit to a new peer pool. The first-load row bypasses that cache by using a fresh process per sample. It includes first-use library initialization and dropping the returned pool handle, with a single observation per process. File reads and process launch occur before timing. The OS page cache was left warm. Descriptor loading is a setup cost and does not enter the message rows.

The six blocks alternate peer order and use all six permutations of the three warm operations. Each warm cell performs an untimed 10% warmup, then 3,000 iterations for repeat pool load or 100,000 for each message operation. Both libraries run from one release executable pinned to logical CPU 4 on an AMD EPYC 9V74, Linux 6.18.64 x86-64. This is a single fixture with no nested payload, maps or repeated elements on the wire. The numbers describe these APIs and object lifetimes. They do not measure reflection feature parity, allocations, broad schema performance, generated codec speed, or gRPC.

## Replay

Start from a checkout containing this evidence. Use a clean candidate checkout for packaging. The command checks the archive hash before compiling either peer. The binary used here was built with rustc 1.100.0, locked Prost 0.14.4, prost-reflect 0.16.5, and pbrs 0.2.4 with the `reflect` feature. Protoc 35.1 generated the 437-byte FileDescriptorSet. [Consumer manifest](consumer.toml) · [Dependency lock](consumer.lock)

```sh
src=$(pwd)
work=$(mktemp -d)
candidate="$work/candidate"
bench="$work/screen"
export CARGO_TARGET_DIR="$work/target"
git worktree add --detach "$candidate" 9b3b3377510308e7a9838d18788765a36aaaaf6b
cargo package --locked --no-verify --manifest-path "$candidate/Cargo.toml" -p pbrs
cp -R "$src/docs/evidence/reflection-person-20261207" "$bench"
cd "$bench"
cp consumer.toml Cargo.toml
cp consumer.lock Cargo.lock
archive="$CARGO_TARGET_DIR/package/pbrs-0.2.4.crate"
echo "d48cac237f805fc5a0e54e161683b225c39805491d75c22fdfc083f5073cf5ba  $archive" | sha256sum -c -
tar -xzf "$archive"
protoc -I "$candidate/proto" --descriptor_set_out=person.fds "$candidate/proto/person.proto"
echo "76ecf4e9c3f72b21efcc20613cd1241e11008b97a1610e4098c2c405606260e0  person.fds" | sha256sum -c -
cargo build --release --locked
taskset -c 4 python3 run.py "$CARGO_TARGET_DIR/release/reflection-screen" person.fds > replay.csv
```

Select an available logical CPU when replaying elsewhere. The captured executable SHA-256 was `64e11380a8b248663dd9c2b09aafb0fb4fa7f8ccd5571fced38c4644cb28db2d`. The host and build paths can change that hash.

[Parse setup, allocations and a rejected optimization](parse-cost/README.md)
reproduces the read cost on a later main revision and separates it from
accessing a name already stored in a dynamic message.
