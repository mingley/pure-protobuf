#!/usr/bin/env bash
# Default to file-only verification. Only "run" builds and measures.
set -euo pipefail
cd "$(dirname "$0")"
here=$PWD
sha256sum --quiet -c SHA256SUMS
python3 -B recorded.py | cmp - summary.jsonl
echo "Verified all 60 client rows and 12 paired summaries."
case "${1:-check}" in
    check) exit 0 ;;
    prepare|run) ;;
    *) echo "Choose check, prepare, or run." >&2; exit 2 ;;
esac
: "${root:?set root to the absolute repository path}"
: "${2:?use a fresh absolute output path outside the checkout}"
[[ "$root" == /* && "$2" == /* ]]
shared="$here/../sv-09e"
mkdir "$2"
cp "$shared"/{setup.sh,build.sh,probe.rs,live.rs,server.patch} "$2/"
cd "$2"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true CARGO_TARGET_DIR="$PWD/target"
unset MODES LD_PRELOAD BENCH_ALLOC_FILE
bash setup.sh
(cd src && sha256sum -c "$shared/base.sha256")
if [[ $1 == run ]]; then
    bash build.sh base
fi
patch -d src --batch --fuzz=0 -p1 < "$here/wait.patch"
(cd src && sha256sum -c "$here/client.sha256")
if [[ $1 == prepare ]]; then
    patch -d src --batch --fuzz=0 -p1 < "$here/idle-cancel.patch"
    (cd src && sha256sum -c "$here/test.sha256")
    exit 0
fi
bash build.sh client
for arm in base client; do
    for mode in count time; do
        expected=$(awk -v file="$mode.rs" '$2 == file {print $1}' "$shared/assembled.sha256")
        actual=$(awk 'NR == 2 {print $1}' "$arm/$mode.sha256")
        [[ -n $expected && $actual == "$expected" ]]
    done
done
sha256sum base/{time,count} client/{time,count} > binaries.sha256
measure() {
    local mode=$1 binary=$2
    shift 2
    python3 -B "$here/run.py" "$mode" "base/$binary" "client/$binary" --peer base/time \
        --client "${CLIENT_CPU:-3}" --server "${SERVER_CPU:-2}" "$@" > "$mode.jsonl"
    python3 -B "$here/replay.py" "$mode.jsonl" --mode "$mode" --warm 64 "$@"
}
measure cg time --n 512 --rep 2 --width 52
measure count count --n 1024 --rep 2 --width 52 1021
cat /sys/fs/cgroup/cpu.stat > pre
measure time time --n 8192 --rep 4 --width 52
cat /sys/fs/cgroup/cpu.stat > post
