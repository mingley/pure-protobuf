#!/usr/bin/env bash
# From the repository root. Reuse the UK-07j runner and change only the decoder.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
export d checks="$here/generated.sh"
d=$(mktemp -d)
base=574b01d915c824591d25639a51a794d9dba575d5
src=src/runtime/decode.rs
git show b0aa4ac8f543dcbbb5c347433bc76ea19c314771:"$src" > "$d/fast.rs"
printf '%s  %s\n' 45c9cc81b42f090d1b2cda70d6b0195e3df4d995cbd6021cf75a0692ada5340b "$d/fast.rs" | sha256sum -c -

# Keep the same C peer, generated tag probe, donor and split-wire checks.
# Add zero-length donors at three sizes. Use the original upstream tag cases.
git show "$base:docs/evidence/kernel-byte-runs/replay.sh" |
    sed -e 's|^packet=.*|packet=docs/evidence/kernel-byte-runs|' \
        -e '/^d=$(mktemp -d)/d' -e "s/^base=.*/base=$base/" -e "s|^src=.*|src=$src|" \
        -e '/^if \[\[ ${INLINE:-0} == 1/,/^printf .*/d' \
        -e '/^    cargo run .*tags\/Cargo.toml/a\    bash "$checks" "$d"' \
        -e 's/for input in b1-8/for input in b1-0 b2-0 b16-0 b1-8/' \
        -e '/^python3 -B "$packet\/check.py"/,$d' > "$d/probes.sh"
bash "$d/probes.sh" "${1:-}"
if [[ ${1:-} == --prepare ]]; then exit; fi
python3 -B "$here/check.py" "$d"
if [[ ${1:-} == --check ]]; then exit; fi

: "${CPU:?a quiet CPU}"
ln -s "$d/peer" "$d/bytes/peer"
capture() {
    local from=$1 to=$2
    shift 2
    mkdir -p "$to"
    cat /sys/fs/cgroup/cpu.stat > "$to/pre"
    taskset -c "$CPU" python3 -B "$@" measure "$from" > "$to/timing.jsonl"
    cat /sys/fs/cgroup/cpu.stat > "$to/post"
    python3 -B "$@" "$to"
}
packed=docs/evidence/kernel-packed-decode/timing.py
capture "$d" "$d/ordinary" "$packed"
capture "$d/bytes" "$d/bytes" docs/evidence/kernel-byte-headers/bytes_timing.py
capture "$d" "$d/ordinary/focus" "$packed" --focus
capture "$d/bytes" "$d/bytes/focus" "$here/repeat.py" --focus
taskset -c "$CPU" python3 -B "$here/extra.py" "$d" \
    'varint negative-first f6-256 mixed-256 f16-8' 's1-12 b16-8 b32-8 b256-8 b1-512 b32-512'
taskset -c "$CPU" python3 -B "$here/extra.py" "$d" 'mixed-256 f3-256' 'b2-8 b4-8' additional
capture "$d" "$d/ordinary/wide" "$here/wide.py"
capture "$d" "$d/ordinary/repeat" "$here/wide.py"
taskset -c "$CPU" python3 -B "$here/extra.py" "$d" 'empty f4-32' 'empty' short
python3 -B "$here/check.py" "$d"
