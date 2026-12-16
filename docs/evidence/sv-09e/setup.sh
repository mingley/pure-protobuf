#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
: "${root:?set root to the absolute repository path}"
base=61b9ac333a13dc20ee761594c3d9d0b238ead1ab
# Never extract over an existing source tree.
mkdir src
git -C "$root" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    pbrs-grpc protobuf-tonic examples rustfmt.toml tests/proof/codec_benchmark/src/main.rs | tar -x -C src
test ! -e src/pbrs-grpc/src/bin/prep-srv.rs
if [[ ! -e live.rs ]]; then cp "${LIVE:-../client/live.rs}" live.rs; fi
sha256sum src/Cargo.lock probe.rs live.rs server.patch > inputs.sha256
printf '%s\n' "$base" > source.txt
