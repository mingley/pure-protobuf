#!/usr/bin/env bash
# Run only inside the benchmarking scratch tree after controls.sh.
set -euo pipefail
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
test -f controls/base.text
test -f controls/trial.text
test ! -e same-path-output
mkdir same-path-output
mv base same-path-output/original
trap 'if [[ -d base ]]; then mv base same-path-output/candidate; fi; mv same-path-output/original base' EXIT
cp -r trial base
crate=base/tests/proof/codec_benchmark
cmp "$crate/src/bin/control.rs" "same-path-output/original/tests/proof/codec_benchmark/src/bin/control.rs"
# Force the original target path to regenerate and relink the consumer.
touch base/src/lib.rs base/src/gen_support.rs base/src/codegen/messages.rs "$crate/build.rs"
cargo build --message-format=json-render-diagnostics --release --locked \
    --manifest-path "$crate/Cargo.toml" --bin control > same-path-output/build.jsonl
python3 -B - <<'PY'
import json
from pathlib import Path

events = [json.loads(line) for line in Path("same-path-output/build.jsonl").read_text().splitlines()]
outputs = [Path(e["out_dir"]) / "pbrs/codec_cases.rs" for e in events
           if e["reason"] == "build-script-executed" and "pbrs-codec-proof" in e["package_id"]]
if len(outputs) != 1 or "ScalarsMut => from" not in outputs[0].read_text():
    raise ValueError("expected regenerated scalar specialization")
if not any(e["reason"] == "compiler-artifact" and e["target"]["name"] == "control"
           and not e["fresh"] for e in events):
    raise ValueError("expected a fresh link")
PY
cp "$CARGO_TARGET_DIR/release/control" controls/same-path.time
objcopy --dump-section .text=controls/same-path.text controls/same-path.time same-path-output/copy
(
cd controls
sha256sum *.text
python3 -B - <<'PY'
from pathlib import Path

old = Path("base.text").read_bytes()
for key in ("trial", "same-path"):
    new = Path(key + ".text").read_bytes()
    differences = sum(x != y for x, y in zip(old, new)) + abs(len(old) - len(new))
    print(key, "text sizes", len(old), len(new), "byte differences", differences)
PY
)
