#!/usr/bin/env bash
# Run at the repository root with the protobuf 4.35.1-release C sources.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
base=2f75b7a57c42e80085072546963e6cc5d0798a47
writer=fc374543f20730088cb8b92a242a9b6b9cf033dc
dir=${1:?new absolute directory}
[[ $dir == /* && ! -e $dir && $(protoc --version) == "libprotoc 35.1" ]]
inc=${UPB_INCLUDE:?path to the libupb directory}
: "${CPU:?set an available logical CPU}"
mkdir -p "$dir"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true PYTHONDONTWRITEBYTECODE=1
(cd "$inc" && sha256sum --check "$OLDPWD/docs/evidence/kernel-indexed-set/upb.sha256")
flags=(-O3 -DNDEBUG -std=c11 -I"$inc" -I"$inc/third_party/utf8_range")
gcc "${flags[@]}" -c "$inc/upb/upb.c" -o "$dir/upb.o"
gcc "${flags[@]}" -c "$inc/third_party/utf8_range/utf8_range.c" -o "$dir/utf8.o"
export UPB_LIBRARY="$dir/liblibupb.a"
ar rcs "$UPB_LIBRARY" "$dir/upb.o" "$dir/utf8.o"
# Reuse the canonical, suffix, mutation, C and Callgrind checks. The change
# between the pinned source revisions is confined to the Rust encoder.
export trial="$here/.." W="$dir"
sed -e '/^trial=/d' -e '/^W=$(mktemp -d)/d' \
    -e "s/c1637bccf34338f8907bb07937c2f8c1c10655c4/$base/g" "$trial/replay.sh" >"$dir/verify.sh"
ENCODER_REV="$writer" bash "$dir/verify.sh" --verify
bash "$here/scalar.sh" "$dir" "$base" "$dir/encode.rs"
python3 -B "$here/ids.py" "$dir/ids"
sed 's@/extra/\*@/ids/*@' "$trial/extra.sh" > "$dir/ids.sh"
bash "$dir/ids.sh" >"$dir/ids.txt"
python3 -B "$here/check.py" "$dir"
if [[ ${2:-} == --check ]]; then exit 0; fi
for name in controls peers; do
    output=timing
    if [[ $name == peers ]]; then output=peers; fi
    taskset -c "$CPU" python3 -B "$here/timing.py" "--$name" "$dir" >"$dir/$output.jsonl"
done
python3 -B "$here/timing.py" "$dir"
# To repeat the control schedule on a second CPU, prepare a second
# independent build with --check and point REBUILD at its directory.
if [[ -n ${REBUILD:-} ]]; then
    : "${SECOND_CPU:?set a second quiet logical CPU}"
    cmp "$dir/encode.rs" "$REBUILD/encode.rs"
    taskset -c "$SECOND_CPU" python3 -B "$here/timing.py" --controls "$REBUILD" >"$dir/second.jsonl"
    taskset -c "$CPU" python3 -B "$here/timing.py" --controls "$dir" >"$dir/repeat.jsonl"
    python3 -B "$here/recheck.py" "$dir"
fi
taskset -c "$CPU" python3 -B "$here/batch.py" --capture "$dir" >"$dir/batch-main.jsonl"
python3 -B "$here/batch.py" "$dir/batch-main.jsonl"
if [[ -n ${REBUILD:-} ]]; then
    taskset -c "$SECOND_CPU" python3 -B "$here/batch.py" --capture "$REBUILD" >"$dir/batch-second.jsonl"
    python3 -B "$here/batch.py" "$dir/batch-second.jsonl"
fi
