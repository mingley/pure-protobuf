#!/bin/sh
# usage: run.sh BINARY OUT
# Five short RPC runs and two codec runs. Each takes the machine's benchmark
# lock for under 90 seconds.
set -eu
binary=$1 out=$2
lock="flock -x ${BENCH_LOCK:-/tmp/bench.lock}"
mkdir -p "$out"
for first in 0 4 8 12 16; do
    FIRST_BLOCK=$first $lock "$binary" rpc 4 0.45 > "$out/rpc-$first.csv"
done
$lock "$binary" codec 11 5 tiny typical list > "$out/codec-messages.csv"
$lock "$binary" codec 11 5 packed stream > "$out/codec-bulk.csv"
