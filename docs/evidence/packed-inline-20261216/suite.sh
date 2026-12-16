set -euo pipefail
arm=$1
lib=$(python3 -B - <<'PY'
import json
from pathlib import Path
files = []
for file in Path("target/release/build/pbrs").glob("*/fingerprint/lib-pbrs.json"):
    if "json" in json.loads(file.read_text())["features"]:
        files.extend((file.parent.parent/"out").glob("libpbrs-*.rlib"))
assert len(files)==1
print(files[0])
PY
)
opts=()
for dir in target/release/build/*/*/out;do opts+=(-L "dependency=$dir");done
export GENERATED="$PWD/$arm-generated.rs"
rustc --edition=2024 --crate-name suite -C opt-level=3 -C codegen-units=1 -C lto=thin -C strip=debuginfo \
    "${opts[@]}" --extern pbrs="$lib" -o "$arm.suite" suite.rs
./"$arm.suite"
size -A "$arm.suite" >"$arm.suite.size"
grep -E '^.text ' "$arm.suite.size" "$arm.size"
valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect="*suite::unrelated*" \
    --callgrind-out-file="$arm.suite.cg" "./$arm.suite"
grep -E "^totals:|^summary:|suite::unrelated" "$arm.suite.cg"|head -8
