#!/usr/bin/env bash
# Profile the unmodified generated client. Never add these runs to the score.
set -euo pipefail
: "${SX_GRPC_DIR:?set SX_GRPC_DIR to the pinned bench/grpc}"
: "${GRPC_BENCH_ROOT:?set GRPC_BENCH_ROOT as in bench/sx/README.md}"
[[ $# == 1 && $1 == /* && $GRPC_BENCH_ROOT == /* ]]
[[ -z ${BENCH_ALLOC_FILE:-} && -z ${LD_PRELOAD:-} ]]
listeners=$(ss -Htln 'sport = :50051')
[[ -z $listeners ]] || { echo 'TCP port 50051 is busy' >&2; exit 1; }
mkdir "$1"
mkdir "$1/bin"
ln -s "$GRPC_BENCH_ROOT/bin/server-tonic" "$1/bin/"
ln -s "$GRPC_BENCH_ROOT/bin/client-pbrs" "$1/bin/generated"
cat > "$1/bin/client-pbrs" <<'DRIVER'
#!/usr/bin/env bash
set -euo pipefail
exec valgrind --tool=dhat --num-callers=20 --dhat-out-file="$GRPC_BENCH_ROOT/$shape.dhat" \
    generated --driver pbrs "$@"
DRIVER
chmod +x "$1/bin/client-pbrs"
export PATH="$1/bin:$PATH" GRPC_BENCH_ROOT="$1" IMPLS=tonic CLIENTS=pbrs TRANSPORTS=h2c
export CORES=1 LOADGEN_CPUS=1 LOADGEN_THREADS=1 KINDS=unary PASSES=time REPS=1
export WARMUP=2 MEASURE=3 LOADS=saturated shape
for shape in 1x1 1x8 16x1 16x8; do
    CONNS=${shape%x*} DEPTH=${shape#*x} bash "$SX_GRPC_DIR/run-call.sh" "$1/profile.jsonl"
    gzip "$1/$shape.dhat"
done
