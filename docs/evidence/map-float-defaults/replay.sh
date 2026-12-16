#!/usr/bin/env bash
# From the repository root with protoc 35.1 and both Prost releases cached.
set -euo pipefail
pin=e2a54441734c704558cf326cd1c3cc6a9aedaf24
d="$PWD/docs/evidence/map-float-defaults"
src="$PWD/third_party/protobuf/src"
schema=google/protobuf/test_messages_proto3.proto
message=protobuf_test_messages.proto3.TestAllTypesProto3
[[ $(protoc --version) == 'libprotoc 35.1' ]]
[[ $(git -C third_party/protobuf rev-parse HEAD) == "$(cat vendor/google/SHA)" ]]
out=$(mktemp -d)
echo "Results in $out"
mkdir -p "$out/pbrs" "$out/probe/src"
git archive "$pin" Cargo.toml Cargo.lock README.md build.rs src proto vendor | tar -x -C "$out/pbrs"
cp "$d/main.rs" "$out/probe/src/"
export CARGO_TARGET_DIR="$out/target" CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cd "$out/probe"
for version in 0.14.4 0.14.6; do
    cat > Cargo.toml <<TOML
[package]
name = "map-float-defaults"
version = "0.0.0"
edition = "2024"
publish = false
[workspace]
[dependencies]
pbrs = { path = "../pbrs" }
prost = "=$version"
prost-derive = "=$version"
TOML
    cargo generate-lockfile --offline
    cargo build --locked --offline
    mkdir "$out/$version"
    (
        cd "$out/$version"
        echo "Prost $version"
        "$CARGO_TARGET_DIR/debug/map-float-defaults"
        for sign in positive negative; do
            for codec in pbrs prost; do
                file="$sign.$codec"
                protoc -I"$src" --decode="$message" "$schema" <"$file" >"$file.txt"
                protoc -I"$src" --encode="$message" "$schema" <"$file.txt" >"$file.google"
                expected="$sign.pbrs"
                if [[ $codec == prost ]]; then expected=positive.pbrs; fi
                cmp "$expected" "$file.google"
            done
        done
        cmp payload.pbrs payload.prost
    )
done
diff -r "$out/0.14.4" "$out/0.14.6"
