#!/usr/bin/env bash
# Run from the repository root using the sparse write screen's prerequisites.
set -euo pipefail
out=${1:?new absolute directory}
[[ $out == /* && ! -e $out ]]
mkdir -p "$out"
d="$PWD/docs/evidence/kernel-packed-writes"
base=fc374543f20730088cb8b92a242a9b6b9cf033dc
revision=48fe360e890a29d7167bc80dfbc7c8a548b8c3db
second="$out/independent-build-with-another-path-length"
if [[ ${FIRST_ONLY:-0} == 1 ]]; then
    revision=91644183822e0ae585c013736bc137bb0b9958ac
    second="$out/b"
fi
export CPU=${CPU:-2} PYTHONDONTWRITEBYTECODE=1
other=${SECOND_CPU:-1}
[[ $other != "$CPU" ]]
# Reuse the checked C build and the two generated consumers. Stop before
# the write-specific threshold and enforce the sizing thresholds below.
sed -e '/^python3 .*check.py/,$d' -e "s@^here=.*@here=\"$d/sparse\"@" \
    -e "s/^base=.*/base=$base/" -e "s/^writer=.*/writer=$revision/" \
    "$d/sparse/replay.sh" >"$out/prepare.sh"
sed -e "s/$base/$revision/g" -e "s/2f75b7a57c42e80085072546963e6cc5d0798a47/$base/g" \
    "$d/sizing/scalar.sh" >"$out/scalar.sh"
for dir in "$out/a" "$second"; do
    bash "$out/prepare.sh" "$dir" --check
    cmp <(git show "$revision:src/runtime/encode.rs") "$dir/encode.rs"
    bash "$out/scalar.sh" "$dir"
    (cd "$dir" && size {base,final}/{time,control} scalar/{base,final}/control >size.txt)
done
if [[ $second != "$out/b" ]]; then mv "$second" "$out/b"; fi
python3 -B "$d/item-size/check.py" "$out"
if [[ ${2:-} == --check ]]; then exit 0; fi
for label in a2 b2 b1 a1; do
    cpu=$CPU
    if [[ $label == *1 ]]; then cpu=$other; fi
    taskset -c "$cpu" python3 -B "$d/sizing/timers.py" --capture "$out/${label:0:1}" >"$out/$label.json"
done
python3 -B "$d/sizing/timers.py" "$out"
taskset -c "$CPU" python3 -B "$d/item-size/short.py" --capture "$out/a" >"$out/long-a2.json"
taskset -c "$other" python3 -B "$d/item-size/short.py" --capture "$out/b" >"$out/long-b1.json"
python3 -B "$d/item-size/short.py" "$out"
