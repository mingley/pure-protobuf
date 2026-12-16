set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$1
cd "$here/src"
for mode in count time; do
    {
        echo '#![allow(unsafe_code,missing_docs,reason="diagnostic reuses proof allocator and clock")]'
        cat "$here/probe.rs"
        if [[ "$mode" == count ]]; then
            sed -n '/^mod count {/,/^fn sum(/{ /^fn sum(/!p; }' "$here/src/tests/proof/codec_benchmark/src/main.rs"|sed '/^#\[cfg(feature = "allocations")\]/d'
        else
            echo 'mod count {pub fn start(){} pub fn stop()->(usize,usize){(0,0)}}'
            sed -n '/^fn cpu_ns(/,/^}/p' "$here/src/tests/proof/codec_benchmark/src/main.rs"
        fi
    } >pbrs-grpc/src/bin/prep-srv.rs
    cargo build --locked -p pbrs-grpc --release --bin prep-srv
    mkdir -p "$here/$out"
    cp "$CARGO_TARGET_DIR/release/prep-srv" "$here/$out/$mode"
done
