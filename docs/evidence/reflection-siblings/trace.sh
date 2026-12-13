#!/usr/bin/env bash
# Trace a single fresh serialization with the existing consumer's allocator.
# The fixed array records sizes while metering. Print only after the call.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
label=$1
test -f probe/src/main.rs
git -C "$repo" archive "$2" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C probe/pbrs-0.2.4
if [[ $# == 3 ]]; then patch -p1 -d probe/pbrs-0.2.4 < "$3"; fi
touch probe/pbrs-0.2.4/src/dynamic.rs
mkdir -p probe/src/bin
test ! -e probe/src/bin/trace.rs
trap 'rm -f probe/src/bin/trace.rs' EXIT
python3 -B - <<'PY'
from pathlib import Path

meter = Path("probe/src/meter.rs").read_text()
record = "REQUESTS.fetch_add(1, Relaxed);"
assert meter.count(record) == 1
meter = meter.replace(record, """
            let i = REQUESTS.fetch_add(1, Relaxed) as usize;
            if let Some(slot) = SIZES.get(i) {
                slot.store(allocated as u64, Relaxed);
            }
""")
meter += """
static SIZES: [AtomicU64; 128] = [const { AtomicU64::new(0) }; 128];
pub fn sizes(count: u64) -> Vec<u64> {
    SIZES[..count as usize].iter().map(|v| v.load(Relaxed)).collect()
}
"""
main = Path("probe/src/main.rs").read_text()
i = main.index("fn measure(")
j = main.index("fn main()", i)
main = (main[:i] + """
fn measure(key: &str, _: &str, size: usize, mut action: impl FnMut()) {
    if !key.ends_with("/fresh") {
        action();
        return;
    }
    let (calls, bytes, released) = meter::batch(|| batch(1, &mut action));
    let sizes = meter::sizes(calls);
    assert_eq!(bytes, released);
    assert_eq!(bytes, sizes.iter().sum::<u64>());
    println!("{key} {size} {sizes:?}");
}
""" + main[j:]).replace("mod meter;", "mod meter {\n" + meter + "\n}")
Path("probe/src/bin/trace.rs").write_text(main)
PY
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo build --release --locked --manifest-path probe/Cargo.toml --features measure-alloc --bin trace
"$CARGO_TARGET_DIR/release/trace" native alloc > "$label.trace"
if [[ "$label" == current ]]; then
    "$CARGO_TARGET_DIR/release/trace" peer alloc > peer.trace
fi
