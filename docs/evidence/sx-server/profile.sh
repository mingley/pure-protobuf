#!/usr/bin/env bash
# Isolate the size effect. Use the SX setup from bench/sx/README.md.
set -euo pipefail
: "${GRPC_BENCH_ROOT:?set an absolute GRPC_BENCH_ROOT}"
: "${SX_GRPC_DIR:?set SX_GRPC_DIR}"
[[ $# == 1 && $1 == /* && $GRPC_BENCH_ROOT == /* ]]
root=$1
mkdir "$root"
here=$(cd "$(dirname "$0")" && pwd)
(cd "$SX_GRPC_DIR" && sha256sum -c "$here/../../../bench/sx/fixtures.sha256")
listeners=$(ss -Htln 'sport = :50051')
[[ -z $listeners ]] || exit 1
mkdir -p "$root/codec/data" "$root/bin"
export REAL_SERVER="$GRPC_BENCH_ROOT/bin/server-pbrs"
cp "$GRPC_BENCH_ROOT/bin/loadgen" "$root/bin/"
cat > "$root/bin/server-pbrs" <<'DRIVER'
#!/usr/bin/env bash
exec valgrind --tool=dhat --num-callers=22 --dhat-out-file="$GRPC_BENCH_ROOT/pbrs-$length.dhat" \
  "$REAL_SERVER" "$@"
DRIVER
chmod +x "$root/bin/server-pbrs"
sed -E '/^[[:space:]]*tonic\)/p; /^[[:space:]]*tonic\)/s/tonic/pbrs/g' \
    "$SX_GRPC_DIR/run-call.sh" > "$root/run-call.sh"
export GRPC_BENCH_ROOT="$root" CORES=1 IMPLS=pbrs CLIENTS=loadgen KINDS=stream LOADS=pingpong
export PASSES=time REPS=1 WARMUP=1 MEASURE=2 TRANSPORTS=h2c length
protoc -I "$SX_GRPC_DIR/proto" --decode=bench.Small bench.proto \
    < "$SX_GRPC_DIR/codec/data/small.pb" > "$root/small.txt"
for row in 53-5-1234567890 54-5-1234567890123 55-128-1234567890123; do
    IFS=- read -r length code id <<< "$row"
    input="$root/codec/data/small.pb"
    sed -E "s/^code:.*/code: $code/;s/^id:.*/id: $id/" "$root/small.txt" |
        protoc -I "$SX_GRPC_DIR/proto" --encode=bench.Small bench.proto > "$input"
    [[ $(wc -c < "$input") == "$length" ]]
    if [[ $length == 54 ]]; then cmp "$input" "$SX_GRPC_DIR/codec/data/small.pb"; fi
    bash "$root/run-call.sh" "$root/$length.jsonl"
    python3 -B "$here/../../../bench/sx/server/report.py" "$root/$length.jsonl" --check-rows
    gzip "$root/pbrs-$length.dhat"
done
