#!/usr/bin/env bash
# From the repository root, use a temporary sibling so ../../.. still points to pbrs.
set -euo pipefail
proof=tests/proof/codec_benchmark
scratch=$(mktemp -d tests/proof/ordered-output.XXXXXXXX)
trap 'rm -rf -- "$scratch"' EXIT
cp "$proof"/{Cargo.toml,Cargo.lock,build.rs} "$scratch"
cp -R "$proof"/{src,tests} "$scratch"
sed -i '/::Config::new()$/a\        .btree_map([".cases.Rpc.headers"])' "$scratch/build.rs"
test "$(grep -c 'btree_map' "$scratch/build.rs")" = 2
sed -i '$d' "$scratch/build.rs"
cat >> "$scratch/build.rs" <<'RS'
    for (file, ty) in [
        ("pbrs/codec_cases.rs", "::pbrs::TreeMap<"),
        ("prost/cases.rs", "::prost::alloc::collections::BTreeMap<"),
    ] {
        assert!(fs::read_to_string(out.join(file)).unwrap().contains(ty), "{file}: {ty}");
    }
}
RS
for mode in default owned;do
    opts=()
    if [[ $mode == owned ]];then opts+=(--features owned-messages);fi
    cargo test --locked --manifest-path "$scratch/Cargo.toml" "${opts[@]}" --test output
done
