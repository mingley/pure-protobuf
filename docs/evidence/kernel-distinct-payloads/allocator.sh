#!/usr/bin/env bash
# Reuse the two unmodified clone builds and change malloc on every arm.
set -euo pipefail
root=${1:?path to results}
lib=${JEMALLOC:-/lib/x86_64-linux-gnu/libjemalloc.so.2}
test -r "$lib"
driver=docs/evidence/kernel-byte-payloads/controls.py
for phase in first repeat; do
    cpu=2
    if [[ $phase == repeat ]]; then cpu=1; fi
    src="$root/$phase/clone/extras"
    out="$root/$phase/jemalloc"
    mkdir "$out"
    for arm in base/time fast/time peer; do
        args=("$src/data/unique1024" read 1)
        if [[ $arm == peer ]]; then args=("$src/desc" "$src/data/unique1024" 1); fi
        LD_PRELOAD="$lib" LD_DEBUG=bindings "$src/$arm" "${args[@]}" 2> "$out/bindings" >/dev/null
        for symbol in malloc free; do
            grep -F "binding file $src/$arm " "$out/bindings" |
                grep -F " to $lib " | grep -F "symbol \`$symbol'" >/dev/null
        done
        echo "$phase $arm uses $lib"
    done
    rm "$out/bindings"
    cat /sys/fs/cgroup/cpu.stat > "$out/pre"
    taskset -c "$cpu" env LD_PRELOAD="$lib" python3 -B "$driver" measure "$src" > "$out/timing.jsonl"
    cat /sys/fs/cgroup/cpu.stat > "$out/post"
    python3 -B "$driver" report "$out"
done
