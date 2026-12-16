#!/usr/bin/env bash
# Keep the UK-07y peer, fixtures and measurements fixed. Change only the two
# Rust runtime revisions and refresh mtimes after extracting the second one.
set -euo pipefail
before=5b2f3166c91e3dd7dfc3a84182ac2d49013ee584
after=80f64fe63bd0f989689fa967ce3ad4b433756bdc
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
