#!/usr/bin/env bash
# Run from a new directory outside the checkout. Reuse the PK-04bh consumer.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../repeated-reservation-20261214"
if [[ "$1" == base ]]; then
    sed '/let len = if mode.contains("vary") {/c\
        let len = if mode.contains("empty") { 0 }\
            else if mode.contains("pair") { 2 }\
            else if mode.contains("short") { 23 }\
            else if mode.contains("medium") { 127 }\
            else if mode.contains("below") { 4095 }\
            else if mode.contains("limit") { 4096 }\
            else if mode.contains("vary") {' "$prior/batch.rs.inc" > batch.rs.inc
fi
sed -e 's/^base=.*/base=b0796d3396bc2a59c73a87e767397de6c6b795fe/' \
    -e 's|cat "$here/batch.rs.inc"|cat "$PWD/batch.rs.inc"|' "$prior/build.sh" > build.inc
bash -c 'source build.inc' "$prior/build.sh" "$1"
