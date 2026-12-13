#!/usr/bin/env bash
# Reconstruct both rejected trees in a disposable local clone.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
git clone --quiet --shared --no-checkout "$repo" "${1:?new scratch directory}"
cd "$1"
for version in narrow ordered; do
    git read-tree f12856d45376b6e1ac79e25a8bb8e6f2b8a1d00e
    git apply --cached "$here/$version.patch"
    git write-tree | tee "$version.tree"
done
test "$(cat narrow.tree)" = 94f3bf19ac23b032223f065a90c0e0c725dd6524
test "$(cat ordered.tree)" = a3efc12b67f8cc6adccca892b26396da89fbe473
