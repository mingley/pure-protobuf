#!/usr/bin/env bash
# New drivers in an independent export. No change to the 51+15 binaries.
set -euo pipefail
out=${1:?output from promotion/build.sh}
protobuf=${2:?clean protobuf 35.1 checkout}
fast=${3:-$out/fast/libfast.a}
here=$(cd "$(dirname "$0")" && pwd)
data=$(cd "$here/../../.." && pwd)
root=$out/probes
rev=$(head -1 "$out/versions.txt")
[[ $out == /* && $protobuf == /* && $fast == /* && ! -e $root ]]
[[ $rev == 353b28fc32ee77022d7f00cb2420cb8a1ca40ec6 ]]
[[ $(git -C "$protobuf" rev-parse HEAD) == "$(cat "$out/source/vendor/google/SHA")" ]]
git -C "$protobuf" diff --quiet HEAD --
[[ $(sha256sum "$fast" | cut -d' ' -f1) == "$(awk '/libfast.a$/ {print $1}' "$out/versions.txt")" ]]
mkdir "$root"
cp "$out/table" "$root/"
export CARGO_INCREMENTAL=0 BATCH_RS="$out/generated/generated.rs"
for role in base compact; do
    src=$root/src-$role
    kernel=$src/bench/kernel
    mkdir "$src"
    git archive "$rev" Cargo.toml Cargo.lock README.md build.rs bench/kernel | tar -x -C "$src"
    if [[ $role == base ]]; then
        git archive "$rev" src | tar -x -C "$src"
    else
        cp -R "$out/source/src" "$src/"
    fi
    cp "$data"/{driver.rs,peer-owners.c} "$here"/{disposal.rs,disposal.c} "$kernel/"
    patch --batch --fuzz=0 -p1 -d "$kernel" < "$here/drivers.patch"
    export CARGO_TARGET_DIR="$root/target-$role"
    cargo build --release --locked --manifest-path "$kernel/Cargo.toml" --bin kernel-bench
    cp "$CARGO_TARGET_DIR/release/kernel-bench" "$root/$role"
done
gcc -std=c11 -O3 -DNDEBUG -DUPB_ENABLE_FASTTABLE -pthread \
    -I"$protobuf" -I"$protobuf/upb/reflection/cmake" -I"$protobuf/third_party/utf8_range" \
    "$kernel/peer-owners.c" "$fast" -lm -o "$root/upb"
{
    echo "$rev"
    sha256sum "$fast" "$here"/{build.sh,drivers.patch,disposal.c,disposal.rs}
    cd "$root"
    sha256sum base compact upb table src-compact/bench/kernel/{driver.rs,peer-owners.c,timing.rs}
} > "$root/versions.txt"
