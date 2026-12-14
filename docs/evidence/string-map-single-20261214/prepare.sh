#!/usr/bin/env bash
# Use a fresh directory outside the checkout. Prepare the earlier consumer without compiling it twice.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../string-map-output-20261214"
setup="$here/../packed-byte-sibling-20261214/build.sh"
base=6381e11cbf7cf61a876e7aace970b5d20b91925b
test ! -e src
sed -e "s/^base=.*/base=$base/" -e '/^mkdir "\$1"$/,$d' "$setup" > prepare.inc
bash -c 'source prepare.inc' "$setup" old
cp "$prior"/{build.sh,profile.sh,maps.rs.inc} .
ln -s "$here/maps.py" .
git apply "$here/boundaries.patch"
bash build.sh base
