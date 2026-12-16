#!/usr/bin/env bash
# From the repository root, set UPB_INCLUDE and choose two quiet CPUs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
base=b4c4ea10127cd63f580805c17abc98e2726a3b96
writer=525860a3da24bd3d6e6dfd247827aec976c593e3
dir=${1:?new absolute output directory}
[[ $dir == /* && ! -e $dir ]]
: "${CPU:?select a quiet CPU}"
# Keep the original schema, pinned C upb inputs, allocation probes and edit checks.
# Stop before the earlier study tests its fixed-width performance targets.
sparse=$here/../sparse
sed -e '/^python3 .*check.py/,$d' -e "s@^here=.*@here=\"$sparse\"@" \
    -e "s/^base=.*/base=$base/" -e "s/^writer=.*/writer=$writer/" \
    "$sparse/replay.sh" | bash -s -- "$dir"
git show "$writer:src/runtime/encode.rs" | cmp - "$dir/encode.rs"
bash "$here/scalar.sh" "$dir"
(cd "$dir" && size {base,final}/{time,control,pbrs} scalar/{base,final}/time > size.txt)
python3 -B "$here/check.py" "$dir"
if [[ ${2:-} == --check ]]; then exit 0; fi
bash "$here/capture.sh" "$dir"
