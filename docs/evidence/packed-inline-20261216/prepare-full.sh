set -euo pipefail
repo=$1
rev=d4465f741da3aa18d80d0d60659437424d550126
mkdir full
cd full
sed "s/^rev=.*/rev=$rev/" "$repo/docs/evidence/packed-split-20261216/prep.sh" > fixture.sh
bash fixture.sh "$repo"
proof=src/tests/proof/codec_benchmark
entry=$proof/src/main.rs
cmp "$entry" "../$entry"
mkdir "$proof/src/bin"
{
    sed '/^fn p_ids(/,$d' "$entry"
    sed -n '/^\/\/ One indirect dispatch/,/^fn main()/p' "$entry"
    cat <<'RS'
    let a = std::env::args().collect::<Vec<_>>();
    let n = a[3].parse::<i64>().unwrap();
    let iters = a[4].parse::<u64>().unwrap();
    assert_eq!(a[1], "pbrs");
    assert_eq!(a[2], "parse");
    let peer = r::Ids { ids: (0..n).collect() };
    let bytes = peer.encode_to_vec();
    let m = p::Ids::parse(&bytes).unwrap();
    assert_eq!(m.ids().iter().collect::<Vec<_>>(), peer.ids);
    assert_eq!(m.serialize().unwrap(), bytes);
    measure(iters, || p::Ids::parse(black_box(&bytes)).unwrap());
}
RS
} > "$proof/src/bin/isolated.rs"
sed -i '/^    println!("cargo:rerun-if-changed=/i\    let generated = out.join("pbrs/codec_cases.rs");\n    assert_eq!(fs::read(\&generated).unwrap(), fs::read("original.rs").unwrap());\n    fs::copy("cohort.rs", generated).unwrap();\n    println!("cargo:rerun-if-changed=cohort.rs");' "$proof/build.rs"
cp ../base-generated.rs "$proof/original.rs"
