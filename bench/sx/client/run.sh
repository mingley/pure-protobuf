#!/usr/bin/env bash
# One CPU for the server, one for each client. SX owns the loopback process
# lifecycle, the TLS fixture, counters and per-case command line.
set -euo pipefail
: "${SX_GRPC_DIR:?set SX_GRPC_DIR to the pinned SX bench/grpc directory}"
: "${GRPC_BENCH_ROOT:?set GRPC_BENCH_ROOT to the directory containing bin/}"
[[ $# == 1 && $1 == /* && ! -e $1 && ! -L $1 && $GRPC_BENCH_ROOT == /* ]] || {
    echo 'use an absolute benchmark root and a new absolute JSONL path' >&2
    exit 2
}
[[ -z ${LD_PRELOAD:-} && -z ${BENCH_ALLOC_FILE:-} ]] || {
    echo 'clear inherited LD_PRELOAD and BENCH_ALLOC_FILE before timing' >&2
    exit 2
}
unset BENCH_ALLOC_FILE
here=$(cd "$(dirname "$0")" && pwd)
(cd "$SX_GRPC_DIR" && sha256sum --check "$here/../fixtures.sha256") >&2
listeners=$(ss -Htln 'sport = :50051')
[[ -z $listeners ]] || { echo 'TCP port 50051 is busy' >&2; exit 1; }

export IMPLS=${IMPLS:-tonic}
case $IMPLS in
    tonic) server=server-tonic ;;
    go) server=server-go ;;
    cpp-callback) server=server-cpp ;;
    *) echo 'select one server with IMPLS=tonic, go or cpp-callback' >&2; exit 2 ;;
esac
src=$GRPC_BENCH_ROOT/bin
for f in "$server" client-pbrs loadgen alloc-count.so; do
    test -f "$src/$f" || { echo "missing $src/$f" >&2; exit 2; }
done
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/bin"
ln -s "$src/$server" "$src/loadgen" "$src/alloc-count.so" "$work/bin/"
ln -s "$src/client-pbrs" "$work/bin/generated"
# Use the same executable for both generated clients. Only allocation runs
# preload the SX counter, with a private file separate from the server's.
cat >"$work/bin/client-pbrs" <<'WRAPPER'
#!/usr/bin/env bash
set -euo pipefail
for arg in "$@"; do
    if [[ $arg == --alloc-file ]]; then
        rm -f -- "$GRPC_BENCH_ROOT/client-counts"
        export BENCH_ALLOC_FILE="$GRPC_BENCH_ROOT/client-counts"
        export LD_PRELOAD="$GRPC_BENCH_ROOT/bin/alloc-count.so"
    fi
done
exec "$GRPC_BENCH_ROOT/bin/generated" --driver "${0##*client-}" "$@"
WRAPPER
chmod +x "$work/bin/client-pbrs"
ln -s client-pbrs "$work/bin/client-tonic"

export GRPC_BENCH_ROOT="$work" CORES=1 LOADGEN_CPUS=1 LOADGEN_THREADS=1 CONNS=16 DEPTH=8
export TRANSPORTS='h2c tls' KINDS='unary stream' LOADS='pingpong saturated'
export WARMUP=2 MEASURE=5 ALLOC_MEASURE=3
# Rotate the first driver. Keep the raw h2 generator separate from the
# generated clients, and collect allocation costs outside the timing rows.
rep=0
for order in 'pbrs tonic loadgen' 'tonic loadgen pbrs' 'loadgen pbrs tonic'; do
    rep=$((rep + 1))
    REPS=$rep PASSES=time CLIENTS="$order" bash "$SX_GRPC_DIR/run-call.sh" "$1"
done
PASSES=alloc CLIENTS='tonic pbrs' bash "$SX_GRPC_DIR/run-call.sh" "$1"
python3 -B "$here/report.py" "$1" --server "$IMPLS"
