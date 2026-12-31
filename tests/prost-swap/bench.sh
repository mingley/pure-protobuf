#!/usr/bin/env bash
# Times FastMessage against Prost and saves raw results.
# usage: bench.sh NEW_DIRECTORY [PROCESSES] [BLOCKS]
set -euo pipefail
out=${1:?usage: bench.sh NEW_DIRECTORY [PROCESSES] [BLOCKS]}
processes=${2:-6}
blocks=${3:-16}
cpu=${BENCH_CPU:-2}
lock=${BENCH_LOCK:-/tmp/bench.lock}
here=$(cd "$(dirname "$0")" && pwd)
mkdir "$out"
out=$(cd "$out" && pwd)

flock -s "$lock" cargo build --release --locked --manifest-path "$here/Cargo.toml" --bin swap-bench
bench=$here/target/release/swap-bench

{
    git -C "$here" log -1 --format='commit %H'
    git -C "$here" status --porcelain | sed 's/^/changed /'
    rustc --version
    cargo tree --locked --manifest-path "$here/Cargo.toml" --depth 1 -e normal --prefix none |
        grep -E '^(prost|bytes)' | sed 's/ (.*//'
    grep -m1 'model name' /proc/cpuinfo
    uname -srm
    echo "processes $processes, blocks $blocks, cpu $cpu"
} >"$out/versions.txt"

# A fresh process has a different heap and code layout.
for process in $(seq "$processes"); do
    flock -x "$lock" taskset -c "$cpu" "$bench" time "$blocks" |
        awk -v p="$process" 'NR == 1 { if (p == 1) print "process," $0; next } { print p "," $0 }'
done | gzip -n >"$out/time.csv.gz"

# Instructions per operation, from the difference of two run lengths.
if command -v valgrind >/dev/null; then
    instructions() {
        valgrind --tool=callgrind --callgrind-out-file=/dev/null "$bench" count "$@" 2>&1 |
            sed -n 's/.*Collected : //p'
    }
    echo "shape,op,arm,instructions_per_op" >"$out/instructions.csv"
    "$bench" list | while read -r shape op arm; do
        [ "$arm" = control ] && continue
        case $op in unary_* | stream_*) continue ;; esac
        n=64
        case $shape in page_10*) n=4 ;; esac
        few=$(instructions "$shape" "$op" "$arm" "$n")
        many=$(instructions "$shape" "$op" "$arm" $((n * 3)))
        echo "$shape,$op,$arm,$(((many - few) / (n * 2)))"
    done >>"$out/instructions.csv"
fi

python3 "$here/summarize.py" "$out"
