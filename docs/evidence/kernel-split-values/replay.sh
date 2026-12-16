#!/usr/bin/env bash
# Keep the UK-07y peer, fixtures and measurements fixed. Change only the two
# Rust runtime revisions and refresh mtimes after extracting the second one.
set -euo pipefail
before=68f5d1dff7089af1420d09d2d75898e9cdf4207a
after=df02f89794c670f86359686494783d5c078e4b31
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
