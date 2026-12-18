#!/usr/bin/env bash
# Compare the current Rust kernel, its baseline and C upb with frozen drivers.
# Run at the repository root. Use a new absolute directory for each comparison.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:?absolute output directory}
[[ $out == /* && ! -e $out ]] || { echo 'Choose a new absolute path' >&2; exit 1; }
: "${UPB_INCLUDE:?protobuf 4.35.1-release libupb directory}"
[[ $(protoc --version) == 'libprotoc 35.1' ]] || { echo 'Use protoc 35.1' >&2; exit 1; }
base=770d5d517f6d66dfc16f949641f1fa327c694e0a
# Keep the C peer, schema, Rust consumer, clock and allocator identical
# across revisions. Fetch the baseline first when using a shallow checkout.
git cat-file -e "$base^{commit}" || { echo "Run git fetch origin $base first" >&2; exit 1; }
mkdir -p "$out"/{probe/src,arm,data,base,current,peer}
export CARGO_TARGET_DIR="$out/target"
git archive "$base" Cargo.toml Cargo.lock README.md build.rs rustfmt.toml src proto vendor |
    tar -x -C "$out/arm"
git archive "$base" \
    docs/evidence/kernel-byte-headers/packed.proto \
    docs/evidence/kernel-byte-payloads/{copy.rs,copy.c,controls.py,heap.rs} \
    docs/evidence/kernel-packed/{replay.sh,cases.py,upb-write/peer.c} \
    docs/evidence/kernel-packed-decode/{read.rs,read.c,timing.py} \
    docs/evidence/kernel-upb-lifecycle-20261207/unknown-first/{probe.lock,probe.rs} |
    tar -x -C "$out"
d="$out/docs/evidence"
probe="$out/probe"
prior="$d/kernel-upb-lifecycle-20261207/unknown-first"
sed -n '/^\[package\]/,/^TOML$/ { /^TOML$/!p; }' "$d/kernel-packed/replay.sh" > "$probe/Cargo.toml"
sed 's/name = "unknown-storage"/name = "kernel-packed"/' "$prior/probe.lock" > "$probe/Cargo.lock"
sed -n '/^fn cpu_ns()/,/^}/p' "$prior/probe.rs" > "$probe/src/clock.rs"
protoc -I"$d/kernel-byte-headers" --rust_out="$probe/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
sed -n 's/.*build_mini_table("\(.*\)");.*/\1/p' "$probe/src/packed.u.pb.rs" | tr -d '\n' > "$out/desc"

# The crate build normally leaves C assertions enabled even in release mode.
# Compile the same amalgamated sources with the C release flags explicitly.
flags=(-O3 -DNDEBUG -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range")
gcc -std=c99 "${flags[@]}" -DUPB_BUILD_API=1 -c "$UPB_INCLUDE/upb/upb.c" -o "$out/peer/upb.o"
gcc -std=c99 "${flags[@]}" -c "$UPB_INCLUDE/third_party/utf8_range/utf8_range.c" -o "$out/peer/utf8.o"

for role in base current; do
    if [[ $role == current ]]; then
        mv "$out/arm/src" "$out/base/src"
        cp -R src "$out/arm/"
        cp Cargo.toml build.rs "$out/arm/"
    fi
    for op in parse clone heap; do
        case $op in
            parse) driver="$d/kernel-packed-decode/read" ;;
            clone) driver="$d/kernel-byte-payloads/copy" ;;
            heap) driver="$d/kernel-byte-payloads/heap" ;;
        esac
        if [[ $role == base && $op != heap ]]; then
            gcc -std=c11 "${flags[@]}" -I"$d/kernel-packed/upb-write" "$driver.c" \
                "$out/peer/upb.o" "$out/peer/utf8.o" -lm -o "$out/peer/$op"
        fi
        cp "$driver.rs" "$probe/src/main.rs"
        cargo build --release --locked --manifest-path "$probe/Cargo.toml"
        cp "$out/target/release/kernel-packed" "$out/$role/$op"
    done
done
cd "$out"
python3 -B - <<'PY'
import csv
import itertools
from pathlib import Path
import random
from statistics import median
import subprocess
import sys
sys.path.insert(0, 'docs/evidence/kernel-byte-payloads')
from controls import messages, wire

roles = ('base', 'current', 'peer')
rng = random.Random(7164)
with open('raw.csv', 'w') as raw, open('heap.txt', 'w') as heap:
    writer = csv.writer(raw, lineterminator='\n')
    writer.writerow(('case', 'operation', 'order', 'role', 'n', 'cpu_ns', 'batch_p50_ns', 'batch_p99_ns'))
    print('Median CPU ns/op          base  current  C upb')
    for name, _, field, values in messages():
        path = Path('data', name)
        path.write_bytes(wire(field, values))
        for role in roles[:2]:
            stats = subprocess.check_output([role + '/heap', path], text=True).split()
            print(name, role, *stats, file=heap)
        for op in ('parse', 'clone'):
            samples = {role: [] for role in roles}
            orders = list(itertools.permutations(roles))
            rng.shuffle(orders)
            n = max(4, 4096 // len(values))
            for order in orders:
                for role in order:
                    args = ['desc', path] if role == 'peer' else [path, 'read']
                    cmd = [role + '/' + op, *args, str(n)]
                    cpu, p50, p99 = map(int, subprocess.check_output(cmd).split())
                    samples[role].append(cpu / (256 * n))
                    writer.writerow((name, op, '-'.join(order), role, n, cpu, p50, p99))
            print(f'{name:14} {op:6}', *(f'{median(v):7.1f}' for v in samples.values()), flush=True)
PY
