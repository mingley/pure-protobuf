set -euo pipefail
b="$CARGO_TARGET_DIR/release/build"
args=()
for dir in "$b"/*/*/out;do args+=(-L "dependency=$dir");done
for f in "$b"/http/*/out/libhttp-*.rlib;do args+=(--extern "http=$f");done
for f in "$b"/tokio/*/out/libtokio-*.rlib;do args+=(--extern "tokio=$f");done
for f in "$b"/pbrs-grpc/*/out/libpbrs_grpc-*.rlib;do args+=(--extern "pbrs_grpc=$f");done
{
   echo 'use std::time::Duration;use pbrs_grpc::Status;use pbrs_grpc::timeout::{deadline_from,remaining_timeout};'
   sed -n '/^const MAX_DIGITS_VALUE/,/^\/\/\/ Turn an optional /{ /^\/\/\/ Turn an optional /!p; }' src/pbrs-grpc/src/timeout.rs
   sed -n '/^#\[cfg(test)\]/,$p' src/pbrs-grpc/src/timeout.rs
   cat <<'RS'
#[test]
fn wire_unchanged_from_base(){
    for n in (0..100_000_000_000_000_000_u64).step_by(999_999_999_991) {
      let d = Duration::from_nanos(n);
      let old = pbrs_grpc::timeout::encode_timeout(d);
      assert_eq!(old, encode_timeout(d));
      assert_eq!(old.as_bytes(), timeout_header(d).unwrap().as_bytes());
    }
    for n in [u64::MAX, 100_000_000, 99_999_999, 99_999_999 * 3_600, 99_999_999 * 60] {
      for sub in [0,1,999_999_999] {
        let d = Duration::new(n, sub);
        let old = pbrs_grpc::timeout::encode_timeout(d);
        assert_eq!(old, encode_timeout(d));
        assert_eq!(old.as_bytes(), timeout_header(d).unwrap().as_bytes());
      }
    }
}
RS
} > extracted.rs
rustc --edition=2024 --test -C opt-level=2 -C codegen-units=16 -C lto=false "${args[@]}" extracted.rs -o extracted
./extracted
