set -euo pipefail
repo=$1
rev=141f2434e892f9ac433e24653ef02e51634e0c57
here="$repo/docs/evidence/packed-construction-20261211"
mkdir src
git -C "$repo" archive "$rev" Cargo.toml Cargo.lock README.md build.rs src proto vendor tests/proof/codec_benchmark |tar -x -C src
entry=src/tests/proof/codec_benchmark/src/main.rs
cp "$entry" main.rs.orig
{
    sed '/^fn sum(/,$d' main.rs.orig
    sed '/^    match (peer, case) {/a\        ("pbrs", "constset") if n==16 => measure(iters, || { let mut m = p::Ids::new(); m.set_ids(0..16); m }),\n        ("prost", "constset") if n==16 => measure(iters, || r::Ids { ids: (0..16).collect() }),\n        ("pbrs", "constset") if n==256 => measure(iters, || { let mut m = p::Ids::new(); m.set_ids(0..256); m }),\n        ("prost", "constset") if n==256 => measure(iters, || r::Ids { ids: (0..256).collect() }),' "$here/packed.rs"
} > "$entry"
sed '/^CASES = {/a\    "constset16": 300000, "constset256": 100000,' "$here/measure.py" > measure.py
sed 's/pbrs_codec_proof::main/packed_window/g;s/fresh packed setter and first write, 16 words/generated setter, 16 int64 IDs/;s/reused output, 4096 iterations and warm-up/1,000 iterations excluding warm-up/' "$repo/docs/evidence/packed-conversion-20261212/flame.py" > flame.py
