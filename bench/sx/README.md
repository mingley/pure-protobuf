# Run pbrs in the SX benchmark

[Results and gaps](../../docs/evidence/sx-codec/README.md) · [SX's 50 comparisons](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md) · [Generated bindings](build.rs)

Use Linux with `protoc`, Cargo, Python 3.10+, `taskset` and two source
trees. The adapter consumes the original schema and binary inputs. It does
not vendor SX or require its compiler to compare Rust implementations.
Build tools and the benchmarks run locally.

## Compare the Rust codecs

Start at the pure-protobuf root. Use a fresh output directory for each run.
The SX driver appends to its result file.

```sh
set -euo pipefail
work=$(mktemp -d)
git clone --no-checkout https://git.swipelab.com/sx/sx.git "$work/sx"
git -C "$work/sx" checkout --detach a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e
export SX_GRPC_DIR="$work/sx/bench/grpc"
export GRPC_BENCH_ROOT="$work/bench"
export CARGO_TARGET_DIR="$work/target"
mkdir -p "$GRPC_BENCH_ROOT/bin"
s="$PWD/bench/sx"
(cd "$SX_GRPC_DIR" && sha256sum -c "$s/fixtures.sha256")
cargo build --locked --release --manifest-path "$SX_GRPC_DIR/Cargo.toml" -p codec-prost
cargo build --locked --release --manifest-path "$s/Cargo.toml"
cargo test --locked --release --manifest-path "$s/Cargo.toml"
cp "$CARGO_TARGET_DIR/release/codec-prost" "$CARGO_TARGET_DIR/release/codec-pbrs" "$GRPC_BENCH_ROOT/bin/"
driver="$GRPC_BENCH_ROOT/bin/codec-pbrs"
"$driver" "$SX_GRPC_DIR/codec/data" --check
DRIVERS="codec-pbrs codec-prost" REPEAT=3 bash "$SX_GRPC_DIR/run-codec.sh" "$work/codec.jsonl"
python3 -B "$s/report.py" "$work/codec.jsonl"
```

The report requires 60 observations. A ratio above one favors pbrs. A
win counts only when pbrs takes less time than every included peer that
repeat. The best peer column uses the lowest median. For the complete
codec comparison, follow [SX's build procedure](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md)
on one host, install `codec-pbrs` beside the other drivers and run this
in the same shell.

```sh
DRIVERS="codec-upb codec-upb-fasttable codec-protobuf-cpp codec-prost codec-go codec-sx codec-pbrs" \
  REPEAT=3 bash "$SX_GRPC_DIR/run-codec.sh" "$work/full.jsonl"
python3 -B "$s/report.py" --full "$work/full.jsonl"
```

This requires 285 observations including the three decode-only variants.
The reporter checks rows and samples. It cannot establish whether files
came from one machine. Keep the original output, build pins and host record
together. Never combine downloaded results with local numbers.

## Include the cost of reading packed values

Use this control when the application actually reads the arrays.
The Rust driver includes an independent Prost arm for the extra operation.
Keep it separate from the SX driver scores.

```sh
for rep in 1 2 3; do
  for impl in pbrs prost; do
    flags=()
    if [ "$impl" = prost ]; then flags=(--prost); fi
    taskset -c 0 "$driver" "$SX_GRPC_DIR/codec/data" --packed "${flags[@]}" |
      sed "s/^{/{\"rep\":\"$rep\",/"
  done
done > "$work/packed.jsonl"
python3 -B "$s/report.py" "$work/codec.jsonl" --packed "$work/packed.jsonl"
python3 -B "$s/test_report.py"
```
