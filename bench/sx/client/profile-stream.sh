#!/usr/bin/env bash
# Use the same generated binary for two separate passes. Never score profiling time.
set -euo pipefail
: "${SX_GRPC_DIR:?set SX_GRPC_DIR to the pinned SX bench/grpc}"
: "${GRPC_BENCH_ROOT:?set GRPC_BENCH_ROOT as in bench/sx/README.md}"
[[ $# -ge 1 && $1 == /* && $GRPC_BENCH_ROOT == /* ]]
here=$(cd "$(dirname "$0")" && pwd)
(cd "$SX_GRPC_DIR" && sha256sum --check "$here/../fixtures.sha256") >&2
[[ -z ${BENCH_ALLOC_FILE:-} && -z ${LD_PRELOAD:-} ]]
listeners=$(ss -Htln 'sport = :50051')
[[ -z $listeners ]] || { echo 'TCP port 50051 is busy' >&2; exit 1; }
out=$1
export REAL_CLIENT="$GRPC_BENCH_ROOT/bin/client-pbrs"
if [[ $# == 2 && $2 == --scheduler ]]; then
    [[ -d $out && ! -e $out/scheduler.jsonl && ! -L $out/scheduler.jsonl ]]
    pass=scheduler
elif [[ $# == 1 ]]; then
    mkdir "$out"
    pass=time
    export MARK
    MARK=$(nm "$REAL_CLIENT" | awk '/client_pbrs5stats.*8Snapshot4take$/ {print $3}')
    [[ -n $MARK && $MARK != *$'\n'* ]] || { echo 'need one Snapshot::take symbol' >&2; exit 1; }
    valgrind --version
else
    echo 'expected an absolute output directory and optional --scheduler' >&2
    exit 2
fi
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/bin"
ln -s "$GRPC_BENCH_ROOT/bin/server-tonic" "$work/bin/"
cat >"$work/bin/client-pbrs" <<'DRIVER'
#!/usr/bin/env bash
set -euo pipefail
driver=${0##*client-}
prefix=()
if [[ $PROFILE == yes ]]; then
    prefix=(valgrind --tool=callgrind --demangle=no --dump-before="$MARK"
        --compress-strings=no --compress-pos=no
        --callgrind-out-file="$GRPC_BENCH_ROOT/$driver-$REPS")
fi
exec "${prefix[@]}" "$REAL_CLIENT" --driver "$driver" "$@"
DRIVER
chmod +x "$work/bin/client-pbrs"
ln -s client-pbrs "$work/bin/client-tonic"
export GRPC_BENCH_ROOT="$work" CORES=1 LOADGEN_CPUS=1 LOADGEN_THREADS=1 IMPLS=tonic
export TRANSPORTS=h2c KINDS=stream LOADS=pingpong PASSES=time WARMUP=2 MEASURE=5
export PROFILE=no
for rep in 1 2 3 4 5 6; do
    if (( rep % 2 )); then order="pbrs tonic"; else order="tonic pbrs"; fi
    REPS=$rep CLIENTS="$order" bash "$SX_GRPC_DIR/run-call.sh" "$out/$pass.jsonl"
done
if [[ $pass == scheduler ]]; then
    grep -q '"client_thread"' "$out/scheduler.jsonl" || {
        echo 'rebuild client-pbrs with --features scheduler-stats' >&2
        exit 1
    }
    exit 0
fi
export PROFILE=yes
for rep in 1 2 3; do
    if (( rep % 2 )); then order="tonic pbrs"; else order="pbrs tonic"; fi
    REPS=$rep CLIENTS="$order" bash "$SX_GRPC_DIR/run-call.sh" "$out/profile.jsonl"
    for client in pbrs tonic; do
        # Part 1 ends just before the start snapshot. Part 2 ends just
        # before the stop snapshot. Reject any unexpected third boundary.
        path="$work/$client-$rep"
        [[ -s $path.1 && -s $path.2 && ! -e $path.3 ]]
        python3 -B - "$REAL_CLIENT" "$path.2" <<'PY' | gzip -n >"$out/$client-$rep.cg.gz"
import sys
from pathlib import Path

binary, profile = map(Path, sys.argv[1:])
data = profile.read_bytes()
for path in (binary, binary.resolve()):
    data = data.replace(bytes(path), b"client-pbrs")
sys.stdout.buffer.write(data)
PY
    done
done
