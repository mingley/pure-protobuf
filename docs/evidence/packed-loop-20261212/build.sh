#!/usr/bin/env bash
# In the PK-14b temporary export, generate two independent binaries.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
meter="$study/../kernel-upb-lifecycle-20261207/message-reuse/probe.rs"
here="$study/../packed-fixed-20261212"
crate=base/tests/proof/codec_benchmark
export CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_RELEASE_DEBUG=1

mkdir -p "$crate/src/bin"
# Reuse the existing allocation probe. At each request record the high
# water mark of live requested bytes, including the net change on realloc.
{
    sed -n '/^fn cpu_ns(/,/^}/p' original.rs
    sed -n '/^#\[cfg(feature = "meter")\]/,/^fn scalars(/{ /^fn scalars(/d; p; }' "$meter" |
        sed -e 's/feature = "meter"/feature = "allocations"/g' \
            -e '/static LIVE: AtomicI64/a\    pub static PEAK: AtomicI64 = AtomicI64::new(0);' \
            -e '/LIVE.fetch_add/a\        PEAK.fetch_max(LIVE.load(Relaxed), Relaxed);'
    cat <<'RS'
fn snapshot() -> (u64, u64, i64, i64) {
    #[cfg(feature = "allocations")]
    {
        let state = counting::snapshot();
        (state.requests, state.requested_bytes, state.live_bytes,
         counting::PEAK.load(std::sync::atomic::Ordering::Relaxed))
    }
    #[cfg(not(feature = "allocations"))]
    { (0, 0, 0, 0) }
}
fn reset_peak() {
    #[cfg(feature = "allocations")]
    counting::PEAK.store(counting::snapshot().live_bytes, std::sync::atomic::Ordering::Relaxed);
}
RS
} > clocks.rs
for bin in append cycle; do
    {
        cat clocks.rs
        if [[ $bin == cycle ]]; then
            sed '/^fn check()/,$d' "$here/fixed.rs" | sed 's#../../../../bench/#../../../../../bench/#'
        fi
        cat "$study/$bin.rs"
    } > "$crate/src/bin/$bin.rs"
done
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" --bin append --bin cycle "${flags[@]}"
    for bin in append cycle; do
        cp "$CARGO_TARGET_DIR/release/$bin" "$1.$bin.$mode"
    done
done
