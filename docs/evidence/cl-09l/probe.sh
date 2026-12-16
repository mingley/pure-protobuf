#!/usr/bin/env bash
# From the repository root. "$out" must be disposable and outside the checkout.
set -euo pipefail
dir=$(cd "$(dirname "$0")" && pwd)
base=eaf949585894c93a9e59e15edda4955ecea49b23
out=${2:?absolute scratch path}
[[ $out == /* && "$out" != "$PWD" && "$out" != "$PWD/"* ]]
if [[ $1 == prepare ]]; then
    mkdir "$out"
    mkdir "$out/src"
    git archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
        pbrs-grpc protobuf-tonic examples rustfmt.toml tests/proof/codec_benchmark/src/main.rs \
        docs/evidence/{sv-09a,cl-09b,sx-record-counts/flame.py} | tar -x -C "$out/src"
    cd "$out"
    cp src/docs/evidence/sv-09a/{probe.rs,build.sh,flame.sh,run.py} .
    patch --batch -p1 < src/docs/evidence/cl-09b/probe.patch
    cp "$dir"/{unpolled.rs,watcher.patch} .
    cat unpolled.rs >> probe.rs
    # Use the same peer in all modes. Allow elapsed budget under instrumentation.
    sed -i '
        s/assert_eq!(r.timeout(), timeout());/verify_cap(r.timeout());/
        /match args\[1\].as_str() {/a\        "inspect" => inspect_call(),
    ' probe.rs
    cat >> probe.rs <<'RS'
fn verify_cap(actual: Option<std::time::Duration>) {
    match (timeout(), actual) {
        (None, None) => (),
        (Some(cap), Some(received)) => assert!(!received.is_zero() && received <= cap),
        pair => panic!("unexpected cap {pair:?}"),
    }
}
RS
    test "$(grep -c 'verify_cap(r.timeout());' probe.rs)" = 4
    grep -q '"inspect" => inspect_call()' probe.rs
    sed -i -e 's/for mode in count time;/for mode in "${MODE:?}";/' build.sh
    sed -i 's/else "time")), "serve"/else mode if mode == "count" else "time")), "serve"/' run.py
    grep -q 'else mode if mode == "count" else "time")), "serve"' run.py
    cp src/pbrs-grpc/src/client/call.rs base.rs
    (cd src && git apply --check ../watcher.patch)
    printf '%s\n' "$base" >source.txt
    sha256sum probe.rs base.rs watcher.patch build.sh run.py src/Cargo.lock >inputs.sha256
    cmp "$dir/inputs.sha256" inputs.sha256
    exit
fi
cd "$out"
test "$(cat source.txt)" = "$base"
test ! -e src/.git
sha256sum --check inputs.sha256
case "$1" in
  build)
    arm=${3:?base or candidate}
    export MODE=count
    [[ $arm =~ ^(base|candidate)$ ]]
    export CARGO_TARGET_DIR=${TARGET:-"$out/target"} RUSTUP_TOOLCHAIN=1.100.0
    export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=true
    export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_LTO=false
    export CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
    cp base.rs src/pbrs-grpc/src/client/call.rs
    if [[ $arm == candidate ]]; then (cd src && git apply ../watcher.patch); fi
    bash build.sh "$arm"
    sha256sum "$arm/$MODE" src/pbrs-grpc/src/client/call.rs src/pbrs-grpc/src/bin/prep-srv.rs > "$arm/$MODE.sha256"
    tail -n +2 "$dir/$arm/count.sha256" | sha256sum --check -
    "$arm/count" inspect 0 | tee "$arm/inspect.txt"
    if [[ $arm == candidate ]]; then
        python3 -B "$dir/check.py" layout
        python3 -B "$dir/check.py" stack
    fi
    ;;
  counts)
    # The fixed server uses the baseline binary. The allocation counter is per process.
    for arm in base candidate; do
        head -n 1 "$arm/count.sha256" | sha256sum --check -
    done
    for t in 0 5000000; do
        python3 -B run.py count base candidate --client "${CPU:-2}" --server "${CPU:-2}" \
            --rep 3 --n 32 128 --width 54 1024 --timeout-us "$t"
    done >count.jsonl
    python3 -B "$dir/check.py" count
    ;;
  *) exit 2 ;;
esac
