# Reproduce the SX client run against grpc-go

[Results](README.md) · [Pinned Rust source](https://github.com/mingley/pure-protobuf/commit/d4465f741da3aa18d80d0d60659437424d550126) · [SX benchmark](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md)

## Input identity

This is a local reconstruction. A direct SX checkout was unavailable.
For the [pinned SX tree](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc),
we matched nonblank lines from the raw source to the code view and used
the latter to recover blank lines. The Go server, shell launcher, Go module
and sums, schema and allocation hook used UTF-8 with LF and a final newline.
Two Git blob prefixes could be checked independently.

| File | Lines | Bytes | Local Git blob SHA-1 | Published prefix |
| --- | ---: | ---: | --- | --- |
| call/go/main.go | 103 | 2520 | 623fa8e1df9970ff92e7280059d6f36c078028ac | [623fa8e1d](https://git.swipelab.com/sx/sx/commit/9f9d9d423a4a6fbc91d75c777fec17c66f04ccec.diff) |
| run-call.sh | 136 | 5511 | 60382e0e87b79a73900af12a794b47d981eccf6b | [60382e0e8](https://git.swipelab.com/sx/sx/commit/2ac11436d26d3cd5282fa0f59e9b9822c60a2dd2.diff) |
| go.mod | 16 | 402 | 51d44a4ac8de9595b7bfcbe511b80fec2a1b7c1d | — |
| go.sum | 20 | 1798 | ee15a806f4e868b21f84b2feb8b4c6f68f3c92b6 | — |
| proto/bench.proto | 78 | 1315 | 81b883599d3f36a6dd4f2cf7d0ac0749984d5407 | — |
| call/alloc/count.c | 76 | 2077 | c521aece515b5c02bc03298e50af56d62533c4d6 | — |

The schema matched all 259 non-comment tokens in the prior fixture
generator. We reused the [five reconstructed fixtures](../sx-codec/README.md#reproduce-and-interpret)
and the Rust workspace files. All 406 nonblank lines of the load
generator matched its raw view. [Source hashes](sources.sha256) identify
the local inputs. Compare them with a direct checkout and resolve any
differences before drawing conclusions about upstream. A reconstruction
with the same semantics can still differ in whitespace or comments.

## Build

Use Linux x86-64, Go 1.27.4, Rust 1.100.0, Python 3.12 and the
[client prerequisites](../../../bench/sx/README.md#compare-pbrs-grpc-and-tonic-clients).
This run used protoc 35.1 and GCC 14.2 for the counter. SX's
[setup](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/setup.sh)
and [build](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/build.sh)
specify protoc 36.2 and Clang. Both Rust clients share one executable
built with release optimizations, fat LTO and one codegen unit.

From the pure-protobuf root, set `SX_GRPC_DIR` to an absolute path
to `bench/grpc` at the SX commit above. Start with a fresh directory.
The source check prints differences against the reconstruction. Preserve
the actual hashes if they differ. The last check compares the five binary inputs.

```bash
set -euo pipefail
d="$PWD/docs/evidence/sx-client-go"
: "${SX_GRPC_DIR:?absolute path to the pinned bench/grpc tree}"
export SX_GRPC_DIR
work=$(mktemp -d)
mkdir -p "$work/src" "$work/go/pb" "$work/bin"
git archive d4465f741da3aa18d80d0d60659437424d550126 | tar -x -C "$work/src"
(cd "$SX_GRPC_DIR" && sha256sum -c "$d/sources.sha256")
(cd "$SX_GRPC_DIR" && sha256sum -c "$work/src/bench/sx/fixtures.sha256")
export GRPC_BENCH_ROOT="$work/bench" CARGO_TARGET_DIR="$work/target"
export GOBIN="$work/bin" GOTOOLCHAIN=local GOWORK=off
export PATH="$GOBIN:$PATH" RUSTUP_TOOLCHAIN=1.100.0
bin="$GRPC_BENCH_ROOT/bin"
mkdir -p "$bin"
cp -r "$SX_GRPC_DIR"/{go.mod,go.sum,proto,call} "$work/go/"
(
    cd "$work/go"
    go install google.golang.org/protobuf/cmd/protoc-gen-go@v1.36.12
    go install google.golang.org/grpc/cmd/protoc-gen-go-grpc@v1.6.2
    go install github.com/planetscale/vtprotobuf/cmd/protoc-gen-go-vtproto@v0.6.1-0.20240319094008-0393e58bdf10
    protoc -I proto --go_out=pb --go_opt=paths=source_relative \
      --go-grpc_out=pb --go-grpc_opt=paths=source_relative \
      --go-vtproto_out=pb --go-vtproto_opt=paths=source_relative,features=marshal+unmarshal+size+unmarshal_unsafe \
      proto/bench.proto
    sha256sum -c "$d/generated.sha256"
    go build -mod=readonly -o "$bin/server-go" ./call/go
    go mod verify
    cmp go.mod "$SX_GRPC_DIR/go.mod"
    cmp go.sum "$SX_GRPC_DIR/go.sum"
    go version -m "$bin/server-go"
)
cd "$work/src"
cc -O2 -shared -fPIC -o "$bin/alloc-count.so" "$SX_GRPC_DIR/call/alloc/count.c"
cargo build --release --locked --manifest-path "$SX_GRPC_DIR/Cargo.toml" -p loadgen
cargo build --release --locked --manifest-path bench/sx/client/Cargo.toml
cp "$CARGO_TARGET_DIR/release/"{loadgen,client-pbrs} "$bin/"
(cd "$GRPC_BENCH_ROOT" && sha256sum bin/*) > "$work/binaries.sha256"
```

[Generated Go hashes](generated.sha256) identify the stubs. The
[executable hashes](binaries.sha256) identify the four files before
and after this run. Build paths can change the hashes.

## Run

Use two idle CPUs and a free loopback port 50051. Allow about ten
minutes. Each row has a fresh server. The launcher creates a private
certificate authority for this run. Timing and allocation measurements
use disjoint processes.

```bash
unset GOMAXPROCS LD_PRELOAD BENCH_ALLOC_FILE
IMPLS=go bash bench/sx/client/run.sh "$work/go.jsonl"
(cd "$GRPC_BENCH_ROOT" && sha256sum -c "$work/binaries.sha256")
python3 -B bench/sx/client/report.py "$work/go.jsonl" --server go
```
