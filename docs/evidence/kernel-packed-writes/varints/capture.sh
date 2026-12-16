#!/usr/bin/env bash
# Use a fresh build from replay.sh --check. Do not time over previous captures.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
dir=$1
[[ -s $dir/size.txt && ! -e $dir/peers.jsonl && ! -e $dir/timing.jsonl ]]
[[ ${CPU:?} != "${SECOND_CPU:?}" ]]
cat /sys/fs/cgroup/cpu.stat > "$dir/pre"
taskset -c "$CPU" python3 -B "$here/timing.py" --controls "$dir" > "$dir/timing.jsonl"
taskset -c "$CPU" python3 -B "$here/timing.py" --peers "$dir" > "$dir/peers.jsonl"
cat /sys/fs/cgroup/cpu.stat > "$dir/post"
python3 -B "$here/timing.py" "$dir"
sed 's/^CASES = .*/CASES = ("suffix", "varint", "mixed-256")/' "$here/../sparse/batch.py" > "$dir/sizes.py"
for cpu in "$CPU" "$SECOND_CPU"; do
    taskset -c "$cpu" python3 -B "$here/batch.py" --capture "$dir" > "$dir/batch-$cpu.jsonl"
    python3 -B "$here/batch.py" "$dir/batch-$cpu.jsonl"
    taskset -c "$cpu" python3 -B "$here/batch.py" --long --capture "$dir" > "$dir/long-$cpu.jsonl"
    python3 -B "$here/batch.py" --long "$dir/long-$cpu.jsonl"
    taskset -c "$cpu" python3 -B "$dir/sizes.py" --capture "$dir" > "$dir/size-$cpu.jsonl"
    python3 -B "$dir/sizes.py" "$dir/size-$cpu.jsonl"
done
