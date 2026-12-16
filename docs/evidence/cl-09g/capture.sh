#!/usr/bin/env bash
# Four independent servers, two for header observations and two for DHAT.
set -euo pipefail
: "${SX_GRPC_DIR:?set to the pinned SX bench/grpc tree}"
: "${GRPC_BENCH_ROOT:?set to the directory containing bin}"
[[ $# == 1 && -n "$1" && ! -e "$1" ]]
[[ -z ${LD_PRELOAD:-} && -z ${BENCH_ALLOC_FILE:-} ]]
mkdir "$1"
out=$(realpath "$1")
d=$(dirname "$(realpath "$0")")
tls=$PWD/pbrs-grpc/tests/tls_data
port=${PORT:-51474}
bin=$GRPC_BENCH_ROOT/bin
input=$SX_GRPC_DIR/codec/data/small.pb
client=${CLIENT_BIN:-$bin/client-pbrs}
[[ -z $(ss -Htln "sport = :$port") ]] || { echo "Port $port is busy" >&2; exit 1; }

record_inputs() {
    sha256sum "$bin/server-go" "$client" "$input" | awk 'NR==1 {print $1, "server-go"}
        NR==2 {print $1, "client-pbrs"} NR==3 {print $1, "small.pb"}'
}
record_inputs > "$out/inputs.sha256"
grep -qx '7afe579f96243b80a5f411a9664b4aca14a8e77252dbb7035794d4ec14174efa small.pb' "$out/inputs.sha256"

pid=
stop_peer() {
    if [[ -n $pid ]]; then
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
        pid=
    fi
}
trap stop_peer EXIT
for pass in shape heap; do
    for transport in h2c tls; do
        args=()
        ca=()
        opts=()
        url=http
        warmup=${WARMUP_H2C:-3}
        if [[ $transport == tls ]]; then
            url=https
            args=(--tls-cert "$tls/server.crt" --tls-key "$tls/server.key")
            ca=("$tls/ca.crt")
            opts=(--tls-ca "$tls/ca.crt")
            warmup=${WARMUP_TLS:-12}
        fi
        taskset -c "${SCPU:-2}" "$bin/server-go" --addr "127.0.0.1:$port" "${args[@]}" \
            > "$out/$pass-$transport.log" 2>&1 &
        pid=$!
        for i in {1..100}; do
            [[ -n $(ss -Htln "sport = :$port") ]] && break
            sleep .025
        done
        kill -0 "$pid"
        if [[ $pass == shape ]]; then
            timeout 5 taskset -c "${CCPU:-3}" node "$d/shape.cjs" "$url://127.0.0.1:$port" \
                "$input" "${ca[@]}" >> "$out/shape.jsonl"
        else
            taskset -c "${CCPU:-3}" valgrind --tool=dhat --num-callers=20 \
                --dhat-out-file="$out/$transport.dhat" "$client" --driver pbrs \
                --addr "127.0.0.1:$port" --kind unary --warmup "$warmup" --seconds 1 \
                --server-pid "$pid" --msg "$input" --conns 1 --depth 1 --threads 1 "${opts[@]}" \
                --tag impl=go --tag "transport=$transport" --tag cores=1 --tag load=pingpong \
                --tag kind=unary --tag pass=time --tag rep=1 --tag client=pbrs \
                --tag "start=$(date +%s)" > "$out/$transport.json" 2> "$out/$transport.stderr"
        fi
        stop_peer
        if [[ $pass == heap ]]; then gzip "$out/$transport.dhat"; fi
    done
done
record_inputs | cmp - "$out/inputs.sha256"
