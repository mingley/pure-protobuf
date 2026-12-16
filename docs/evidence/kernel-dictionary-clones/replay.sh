#!/usr/bin/env bash
# Keep the UK-07y peer, fixtures and measurements fixed. Change only the two
# Rust runtime revisions and refresh mtimes after extracting the second one.
set -euo pipefail
before=3e860a7296937750d72f52c1d247d3cf78fe3ed6
after=1f71a0b0bd1b78bce88a3d95440d356f4773f53a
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
