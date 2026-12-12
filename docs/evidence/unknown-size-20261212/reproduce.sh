#!/usr/bin/env bash
# Fresh local builds and paired measurements. The checkout stays untouched.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
proof=$(cd "$here/.." && pwd)
repo=$(cd "$proof/../.." && pwd)
tags=(size loop)
revision=26b6e68358333acaacd10c7cf4ed68d740b02ff0
case "$*" in
    "") ;;
    --groups) tags=(group); revision=b39842e1aa4a9e2929501a305adf7c6fa522f845 ;;
    *) echo "Usage: $0 [--groups]" >&2; exit 2 ;;
esac
work=$(mktemp -d)
echo "Results in $work"
cd "$work"
export CARGO_TARGET_DIR="$work/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3
export CARGO_PROFILE_RELEASE_DEBUG=1
bash "$proof/varint-writes-20261212/build.sh" "$repo" base "$revision" > base.log
bash "$proof/owned-writer-20261212/choices.sh"

# Reuse the same generated types, counters and clock for the unknown-field cases.
crate=base/tests/proof/codec_benchmark
{
    sed '/^use prost::Message;/d; /^fn main()/,$d' "$crate/src/main.rs"
    sed -n '1,/^fn main() {$/p' "$proof/unknown-encode-20261212/unknown.rs"
    cat <<'RS'
    let mut fields = pbrs::UnknownFields::default();
    let value = pbrs::rt::capture_unknown_with_depth(&[1], &mut 0, 2, 0, 0).unwrap();
    fields.fields.push(value);
    assert_eq!(fields.encoded_len(), 2);
    fields.fields.retain(|_| false);
    let mut empty = Vec::new();
    fields.encode(&mut empty);
    assert!(empty.is_empty());
    assert_eq!(fields.encoded_len(), 0);
RS
    sed '1,/^fn main() {$/d' "$proof/unknown-encode-20261212/unknown.rs"
} > "$crate/src/bin/unknown.rs"
if [[ ${1:-} == --groups ]]; then
    # Eight groups in four pairs. Group 3 contains group 16 with field 4 = 7.
    sed -i '/"groups" => group.repeat(8),/a\
        "nested" => [0x1b, 0x83, 1, 0x20, 7, 0x84, 1, 0x1c].repeat(4),' "$crate/src/bin/unknown.rs"
fi
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" --bin unknown "${flags[@]}"
    cp target/release/unknown "unknown.$mode"
done

capture_profile() {
    python3 -B - "$proof/owned-instructions-20261212/profile.py" "$@" <<'PY'
import runpy, sys
from pathlib import Path
runpy.run_path(sys.argv[1])["capture"](*map(Path, sys.argv[2:]))
PY
}
capture_profile choices.cpu base.cpu stock
for tag in "${tags[@]}"; do
    mkdir "$tag"
    ln -s ../stock "$tag/stock"
    for binary in *.cpu *.alloc; do ln -s "../$binary" "$tag/$binary"; done
    (cd base && git apply --no-index "$here/$tag.patch")
    for mode in cpu alloc; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
        cargo build --release --locked --bins --manifest-path "$crate/Cargo.toml" "${flags[@]}"
        cp target/release/pbrs-codec-proof "$tag/trial-base.$mode"
        cp target/release/choices "$tag/trial-choices.$mode"
        cp target/release/unknown "$tag/trial-unknown.$mode"
    done
    (cd base && git apply --no-index -R "$here/$tag.patch")
    (
        cd "$tag"
        capture_profile trial-choices.cpu trial-base.cpu trial
        mkdir -p follow/base follow/candidate
        for mode in cpu alloc; do
            ln -s "../../unknown.$mode" "follow/base/$mode"
            ln -s "../../trial-unknown.$mode" "follow/candidate/$mode"
        done
        (cd follow && python3 -B "$proof/unknown-encode-20261212/unknown.py" --run)
        python3 -B "$here/compare.py" --run "$@"
    )
done
