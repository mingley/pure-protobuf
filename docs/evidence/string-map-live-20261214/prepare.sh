#!/usr/bin/env bash
# Use a fresh directory outside the checkout. Prepare the earlier consumer without compiling it twice.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../string-map-output-20261214"
setup="$here/../packed-byte-sibling-20261214/build.sh"
base=6179781db16cd10036a5fbd4038fd3ea88e51856
test ! -e src
sed -e "s/^base=.*/base=$base/" -e '/^mkdir "\$1"$/,$d' "$setup" > prepare.inc
bash -c 'source prepare.inc' "$setup" old
cp "$prior"/{build.sh,profile.sh,maps.rs.inc} .
git apply "$here/../string-map-single-20261214/boundaries.patch"
git apply "$here/live.patch"
bash build.sh base
