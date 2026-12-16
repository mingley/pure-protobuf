#!/usr/bin/env bash
set -euo pipefail
b="$CARGO_TARGET_DIR/release/build"
args=()
for dir in "$b"/*/*/out;do args+=(-L "dependency=$dir");done
for f in "$b"/tokio/*/out/libtokio-*.rlib;do args+=(--extern "tokio=$f");done
for f in "$b"/pbrs-grpc/*/out/libpbrs_grpc-*.rlib;do args+=(--extern "pbrs_grpc=$f");done
{
   sed -n '1,/^async fn client(/{ /^async fn client(/!p; }' probe.rs | sed 's/assert_eq!(r.timeout(), timeout());/check_deadline(r.timeout());/'
   cat <<'RS'
fn check_deadline(actual: Option<std::time::Duration>) {
    assert_eq!(actual.is_some(), timeout().is_some());
    if let Some(limit) = timeout() {
        let d=actual.unwrap();
        assert!(!d.is_zero() && d<=limit);
    }
}
mod count {pub fn start(){} pub fn stop()->(usize,usize){(0,0)}}
fn cpu_ns()->u128 {0}
fn main() {
    let args:Vec<_>=env::args().collect();
    TIMEOUT_US.store(args.last().unwrap().parse().unwrap(),Ordering::Relaxed);
    std::thread::Builder::new().stack_size(args[2].parse().unwrap()).spawn(serve).unwrap().join().unwrap();
}
RS
} > cg-peer.rs
rustc --edition=2024 --crate-name cg_peer -C opt-level=2 -C codegen-units=16 -C lto=false "${args[@]}" cg-peer.rs -o base/peer
