#!/usr/bin/env bash
# Supply an isolated GRPC_BENCH_ROOT with bin/{server-pbrs,server-tonic,loadgen}
# and bin/alloc-count.so. run-call.sh generates its loopback TLS fixture there.
set -euo pipefail
: "${SX_GRPC_DIR:?set SX_GRPC_DIR to the pinned SX bench/grpc directory}"
: "${GRPC_BENCH_ROOT:?set GRPC_BENCH_ROOT to an isolated benchmark directory}"
[[ $# == 1 && $1 == /* && ! -e $1 && ! -L $1 && $GRPC_BENCH_ROOT == /* ]] || {
    echo 'use an absolute benchmark root and a new absolute JSONL output path' >&2
    exit 2
}
here=$(cd "$(dirname "$0")" && pwd)
(cd "$SX_GRPC_DIR" && sha256sum --check "$here/../fixtures.sha256") >&2
listeners=$(ss -Htln 'sport = :50051')
[[ -z $listeners ]] || { echo 'loopback benchmark port 50051 is busy' >&2; exit 1; }

# Keep SX's argument parsing, load generator and timers. Add one server
# to the dispatch table in a disposable copy, leaving both trees clean.
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/codec/data"
cp "$SX_GRPC_DIR/codec/data/small.pb" "$work/codec/data/"
sed -E '/^[[:space:]]*tonic\)/p; /^[[:space:]]*tonic\)/s/tonic/pbrs/g' \
    "$SX_GRPC_DIR/run-call.sh" > "$work/run-call.sh"
[[ $(grep -c 'server-pbrs' "$work/run-call.sh") == 1 ]] || {
    echo 'unexpected run-call.sh dispatch table' >&2
    exit 1
}
export IMPLS=${IMPLS:-"tonic pbrs"}
bash "$work/run-call.sh" "$1"
python3 -B "$here/report.py" "$1" --check-rows
