set -eu
d=${1:?directory}
here=$(cd "$(dirname "$0")" && pwd)
cpu=${2:?cpu}
ext=${3:-}
for s in bytes extras numeric;do
    if [[ -n "$ext" && "$ext" != "$s" ]]; then continue; fi
    case "$s" in
      bytes) driver=docs/evidence/kernel-byte-headers/bytes_timing.py ;;
      numeric) driver=docs/evidence/kernel-packed-decode/timing.py ;;
      extras) driver="$here/controls.py" ;;
    esac
    path="$d/$s"
    test ! -e "$path/timing.jsonl"
    date -u; echo "$path"
    cat /sys/fs/cgroup/cpu.stat > "$path/pre"
    taskset -c "$cpu" python3 -B "$driver" measure "$path" > "$path/timing.jsonl"
    cat /sys/fs/cgroup/cpu.stat > "$path/post"
    wc -l "$path/timing.jsonl"
    if [[ $s = extras ]];then
       python3 -B "$driver" report "$path" > "$path/report.txt"
    else
       python3 -B "$driver" "$path" > "$path/report.txt"
    fi
done
date -u
