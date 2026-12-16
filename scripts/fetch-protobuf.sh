#!/usr/bin/env bash
# Clone protocolbuffers/protobuf at the vendored pin into third_party/protobuf.
# The tree is gitignored (~115MiB); this is how CI/dev gets conformance_test_runner.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PIN="$(cat "$ROOT/vendor/google/PIN")"
SHA="$(cat "$ROOT/vendor/google/SHA")"
DEST="$ROOT/third_party/protobuf"
# A cached version.json does not identify the commit or the code being
# compiled. Leave local checkouts intact, even when the pin has changed.
if [[ ! -e "$DEST/.git" ]]; then
  git clone --depth 1 --branch "$PIN" https://github.com/protocolbuffers/protobuf.git "$DEST"
fi
got="$(git -C "$DEST" rev-parse HEAD)"
if [[ "$got" != "$SHA" ]]; then
  echo "protobuf pin mismatch at $DEST: wanted $SHA got $got. Move the checkout aside or switch to $PIN." >&2
  exit 1
fi
if ! git -C "$DEST" diff --quiet HEAD --; then
  echo "protobuf has tracked changes at $DEST. Preserve them in a separate checkout before using the pin." >&2
  exit 1
fi
echo "verified protobuf $PIN ($SHA) at $DEST"
