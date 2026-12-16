#!/usr/bin/env bash
set -euo pipefail
d=$(cd "$(dirname "$0")" && pwd)
out=${1:?scratch directory}
mkdir "$out/stages"
ln -s "$out/sxtools" "$out/stages/sxtools"
for a in base trial; do
    ln -s "$out/stage-$a" "$out/stages/$a"
done
for role in base trial prost; do
    python3 -B "$d/profile.py" "$out/stages" "$role"
done
python3 -B "$d/profile.py" "$out/stages"
sed 's/SX slice parse and full read/SX shared clone after append, first write/' "$out/sxtools/flame.py" > "$out/stages/draw.py"
for a in base trial; do
    python3 -B "$out/stages/draw.py" "$out/stages/$a-large-shared-stage-write.cg"
done
