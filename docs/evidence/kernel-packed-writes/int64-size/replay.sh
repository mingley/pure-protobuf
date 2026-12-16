#!/usr/bin/env bash
# From the repository root on Linux. See the prerequisites in ../sparse/README.md.
set -euo pipefail
out=${1:?absolute path to a new directory}
[[ $out == /* && ! -e $out ]]
d="$PWD/docs/evidence/kernel-packed-writes"
base=b4c4ea10127cd63f580805c17abc98e2726a3b96
revision=962a30fe9163284644e20766015dc297b5ac27bb
export CPU=${CPU:-2} PYTHONDONTWRITEBYTECODE=1 CARGO_NET_OFFLINE=true
other=${SECOND_CPU:-1}
[[ $other != "$CPU" ]]
mkdir -p "$out"
# Keep the original schema, edit checks, heap probes, C inputs and size timers.
sed -e '/^python3 .*check.py/,$d' -e "s@^here=.*@here=\"$d/sparse\"@" \
    -e "s/^base=.*/base=$base/" -e "s/^writer=.*/writer=$revision/" \
    "$d/sparse/replay.sh" > "$out/prepare.sh"
sed -e "s/fc374543f20730088cb8b92a242a9b6b9cf033dc/$revision/g" \
    -e "s/2f75b7a57c42e80085072546963e6cc5d0798a47/$base/g" \
    "$d/sizing/scalar.sh" > "$out/size-probe.sh"
second="$out/independent"
if [[ ${2:-} == --prepare ]]; then exit; fi
for dir in "$out/a" "$second"; do
    bash "$out/prepare.sh" "$dir"
    cmp <(git show "$revision:src/runtime/encode.rs") "$dir/encode.rs"
    bash "$out/size-probe.sh" "$dir"
    (cd "$dir" && size {base,final}/{time,control,pbrs} scalar/{base,final}/time >size.txt)
    python3 -B "$d/varints/check.py" "$dir"
done
mv "$second" "$out/b"
for label in a2 b2 b1 a1; do
    cpu=$CPU
    if [[ $label == *1 ]]; then cpu=$other; fi
    taskset -c "$cpu" python3 -B "$d/sizing/timers.py" --capture "$out/${label:0:1}" >"$out/$label.json"
done
for label in a2 b1; do
    cpu=$CPU
    if [[ $label == *1 ]]; then cpu=$other; fi
    taskset -c "$cpu" python3 -B "$d/item-size/short.py" --capture "$out/${label:0:1}" >"$out/long-$label.json"
done
for label in a2 b2 b1 a1; do
    cpu=$CPU
    if [[ $label == *1 ]]; then cpu=$other; fi
    taskset -c "$cpu" python3 -B "$d/int64-size/check.py" --capture "$out/${label:0:1}" >"$out/control-$label.jsonl"
done
cat /sys/fs/cgroup/cpu.stat > "$out/a/pre"
taskset -c "$CPU" python3 -B "$d/varints/timing.py" --peers "$out/a" >"$out/a/peers.jsonl"
taskset -c "$CPU" python3 -B "$d/varints/timing.py" --controls "$out/a" >"$out/a/timing.jsonl"
cat /sys/fs/cgroup/cpu.stat > "$out/a/post"
python3 -B "$d/int64-size/check.py" "$out"
python3 -B "$d/sizing/timers.py" "$out"
python3 -B "$d/item-size/short.py" "$out"
python3 -B "$d/varints/timing.py" "$out/a"
