#!/usr/bin/env bash
# Use a fresh directory and the pinned archives from the earlier runtime matrix.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
previous=$(cd "$(dirname "$0")/../packed-fallback-20261212" && pwd)
modules=$(cd "${1:?pass the directory containing base-list.rs and trial-list.rs}" && pwd)
mkdir -- "${2:?pass a new directory}"
cd -- "$2"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
printf 'runtime\tgenerator\tstatus\tmissing_depth_helpers\tmissing_packed_collector\n' > versions.tsv
while read -r checksum archive; do
    version=${archive#pbrs-}
    version=${version%.crate}
    if [[ -n ${PBRS_ARCHIVES:-} ]]; then
        cp "$PBRS_ARCHIVES/$archive" .
    else
        curl -fsSL "https://static.crates.io/crates/pbrs/$archive" -o "$archive"
    fi
    echo "$checksum  $archive" | sha256sum -c -
    mkdir -p "$version/src"
    tar xf "$archive" -C "$version"
    cat > "$version/Cargo.toml" <<TOML
[package]
name = "packed-collector"
version = "0.0.0"
edition = "2024"
[workspace]
[dependencies]
pbrs = { path = "pbrs-$version", version = "=$version" }
TOML
    cp "$previous/main.rs" "$version/src/"
    for side in base trial; do
        cp "$modules/$side-list.rs" "$version/src/list.rs"
        log="$version/$side.log"
        if cargo run --quiet --manifest-path "$version/Cargo.toml" > "$log" 2>&1; then
            result=passed
        else
            result=failed
            grep -q '^error\[' "$log" || { cat "$log" >&2; exit 1; }
            if grep '^error\[' "$log" | grep -vE \
                '^error\[E0425\].*(capture_unknown_with_depth|skip_field_with_number_and_depth)|^error\[E0277\].*Packed<.*cannot be built from an iterator' >&2; then
                exit 1
            fi
        fi
        depth=$(grep -c '^error\[E0425\]' "$log" || true)
        collect=$(grep -c '^error\[E0277\]' "$log" || true)
        printf '%s\t%s\t%s\t%s\t%s\n' "$version" "$side" "$result" "$depth" "$collect" >> versions.tsv
    done
done < "$previous/archives.sha256"
diff -u "$study/versions.tsv" versions.tsv
