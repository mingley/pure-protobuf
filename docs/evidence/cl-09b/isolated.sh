set -euo pipefail
arm=$1
b="$CARGO_TARGET_DIR/release/build"
args=()
for dir in "$b"/*/*/out;do args+=(-L "dependency=$dir");done
for f in "$b"/http/*/out/libhttp-*.rlib;do args+=(--extern "http=$f");done
{
   echo 'use std::time::Duration;'
   sed -n '/^const MAX_DIGITS_VALUE/,/^\/\/\/ Parse a /{ /^\/\/\/ Parse a /!p; }' "${tree:-src}"/pbrs-grpc/src/timeout.rs
   if [[ "$arm" == base ]];then
     echo '#[inline(never)] fn build_header(d:Duration) -> http::HeaderValue { http::HeaderValue::from_str(&encode_timeout(d)).unwrap() }'
   else
     for f in "$b"/pbrs-grpc/*/out/libpbrs_grpc-*.rlib;do args+=(--extern "pbrs_grpc=$f");done
     echo 'use pbrs_grpc::Status;'
     echo '#[inline(never)] fn build_header(d:Duration) -> http::HeaderValue { timeout_header(d).unwrap() }'
   fi
   sed -n '/^mod count {/,/^fn cpu_ns(/{ /^fn cpu_ns(/!p; }' src/tests/proof/codec_benchmark/src/main.rs |sed '/^#\[cfg(feature = "allocations")\]/d'
   cat <<'RS'
#[inline(never)]
fn header_window(input:&[Duration]) {
    for &duration in input.iter().cycle().take(1024) {
        std::hint::black_box(build_header(std::hint::black_box(duration)));
    }
}
fn main(){
  let cases = [Duration::from_secs(5),Duration::from_micros(12_345_678),Duration::from_nanos(100_000_001),Duration::MAX];
  for &d in &cases {
     assert_eq!(build_header(d).as_bytes(), encode_timeout(d).as_bytes());
     count::start();
     std::hint::black_box(build_header(d));
     let (alloc,bytes)=count::stop();
     println!("{{\"deadline\":\"{}\",\"alloc\":{},\"bytes\":{}}}",encode_timeout(d),alloc,bytes);
  }
  header_window(&cases);
}
RS
} > isolated.rs
rustc --edition=2024 -C opt-level=2 -C codegen-units=16 -C lto=false "${args[@]}" isolated.rs -o "$arm-isolated"
valgrind --quiet --tool=callgrind --collect-atstart=no '--toggle-collect=*isolated::header_window' --compress-pos=no --compress-strings=no --separate-callers=32 --callgrind-out-file="$arm-isolated.profile" ./"$arm-isolated" > "$arm-isolated.jsonl"
sed -e 's/codec_pbrs::record_window/isolated::header_window/g' -e 's/first read of all counts in a parsed SX Large/deadline header build/' -e 's/8 fresh messages/1024 builds/' src/docs/evidence/sx-record-counts/flame.py > render_one.py
python3 render_one.py "$arm-isolated.profile"
cat "$arm-isolated.jsonl"
grep '^summary:' "$arm-isolated.profile"
