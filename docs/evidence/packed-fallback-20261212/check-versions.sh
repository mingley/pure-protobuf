#!/usr/bin/env bash
# Read the 3 generated list modules and use a new target outside the checkout.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
modules=$(cd "${1:?pass the directory with the generated list modules}" && pwd)
mkdir -- "${2:?pass a new work directory}"
cd -- "$2"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
while read -r checksum archive; do
    v=${archive#pbrs-}
    v=${v%.crate}
    if [[ -n ${PBRS_ARCHIVES:-} ]]; then
        cp "$PBRS_ARCHIVES/$archive" .
    else
        curl -fsSL "https://static.crates.io/crates/pbrs/$archive" -o "$archive"
    fi
    echo "$checksum  $archive" | sha256sum -c -
    mkdir -p "$v/src"
    tar xf "$archive" -C "$v"
    cat > "$v/Cargo.toml" <<TOML
[package]
name = "packed-cross-check"
version = "0.0.0"
edition = "2024"
[workspace]
[dependencies]
pbrs = { path = "pbrs-$v", version = "=$v" }
TOML
    cp "$here/main.rs" "$v/src/"
    for gen in base trial helper; do
        cp "$modules/$gen-list.rs" "$v/src/list.rs"
        log="$v/$gen.log"
        if cargo run --quiet --manifest-path "$v/Cargo.toml" >"$log" 2>&1; then
            [[ $v != 0.2.0 ]] || { echo "unexpected successful build on $v" >&2; exit 1; }
            echo "$v $gen passed"
        else
            if [[ $v != 0.2.0 ]] || ! grep -q 'error\[E0425\].*capture_unknown_with_depth' "$log" ||
                ! grep -q 'error\[E0425\].*skip_field_with_number_and_depth' "$log"; then
                cat "$log" >&2
                exit 1
            fi
            echo "$v $gen missing both helpers as expected"
        fi
    done
    cargo clean --manifest-path "$v/Cargo.toml" -p pbrs
done < "$here/archives.sha256"
