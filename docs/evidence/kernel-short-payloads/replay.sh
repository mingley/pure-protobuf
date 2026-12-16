#!/usr/bin/env bash
# Keep the UK-07y peer, fixtures and measurements fixed. Change only the two
# Rust runtime revisions and refresh mtimes after extracting the second one.
set -euo pipefail
before=a332b64237f135a716f9e9af3102ce1a24ef0b25
after=fed8b677621fb474757a6a550a112f403c574336
driver=docs/evidence/kernel-byte-payloads
case "${2:-}" in
    parse|clone) script=build.sh ;;
    ownership) script=ownership.sh ;;
    *) echo "Usage: bash $0 /absolute/output parse|clone|ownership" >&2; exit 2 ;;
esac
git show "$before:$driver/$script" |
    sed -e "s/eaf949585894c93a9e59e15edda4955ecea49b23/$before/g" \
        -e "s/71f38e33caa9ab9cc59b5afba00555ca46a9d744/$after/g" \
        -e "s|^here=.*|here=\$PWD/$driver|" \
        -e 's|runtime/{layout,decode}|runtime/{arena,layout,decode}|' |
    bash -s -- "$@"
