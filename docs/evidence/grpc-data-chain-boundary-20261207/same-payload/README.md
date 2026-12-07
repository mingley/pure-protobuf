# Copying one 4,096-byte DATA frame on the native gRPC server

Keep the shipping DATA route. In this same-payload experiment the native server copied exactly 4,096 bytes into the encoder buffer or chained them for a vectored write. Copying joined the trailing HEADERS with its own DATA on 32/32 streams and reduced total socket writes from 99 to 66. Native completion p99 increased in two of four timing blocks. Each route used one binary, the same 16 KiB encoder buffer, 4,105-byte minimum free capacity, original prefix handling and identical four-reply payload. The existing threshold remains the production default. [Earlier warmed boundary screen](../warmed-load/README.md)

| Server route | 4,092 DATA bytes, shared trailers / writes | 4,096 DATA bytes, shared trailers / writes | 4,100 DATA bytes, shared trailers / writes |
|---|---:|---:|---:|
| Native chain at 4,096 | 32 / 66 | 0 / 99 | 0 / 99 |
| Native copy at 4,096 | 32 / 66 | 32 / 66 | 0 / 99 |
| Tonic | 0 / 81 | 0 / 82 | 0 / 82 |

Every wire cell received all 32 streams on one accepted TCP socket. Each stream had one complete DATA frame, initial HEADERS and END_STREAM trailers. The verifier matched server writes to bytes actually read by the client. The counts include eight warmups, 24 scheduled calls and connection/control writes. The −33 write delta includes control traffic, while trailer sharing classifies the 32 RPCs individually.

## Matched offered load

For each 4,096-byte stream the fixed native client sent a 1,024-byte seed-7 noise request and read four 1,013-byte seed-7 noise replies through Prost. Both ends checked full payloads. One connection, depth-eight producers, identity encoding and cap 32 were constant. Each timed cell completed 32 additional sequential warmups on that connection before scheduling at 1,024 RPC/s. In the table all cells completed 1,024/1,024 with 1,024 first-response samples. Triples are chain / copy / Tonic.

| Block | Completed RPC/s | First reply p99 (ms) | Completion p99 (ms) |
|---|---|---|---|
| 1 | 1,023.4 / 1,024.0 / 1,024.2 | 2.033 / 25.002 / 19.190 | 2.043 / 25.148 / 19.523 |
| 2 | 1,023.6 / 1,024.6 / 1,024.1 | 2.048 / 2.059 / 2.103 | 2.068 / 2.063 / 2.105 |
| 3 | 1,024.8 / 1,024.1 / 1,024.8 | 20.593 / 2.063 / 20.898 | 20.595 / 2.064 / 20.899 |
| 4 | 1,024.4 / 1,024.9 / 1,024.5 | 2.104 / 4.142 / 2.061 | 2.109 / 4.143 / 2.065 |

The shorter chain cell in block 1 rejected 62 of 512 at admission. Across all 24 timed cells 18,370/18,432 scheduled calls succeeded and every dispatched call supplied a first sample. All other timing cells, all 2,304 allocator calls and all 216 scheduled wire calls completed. In a separate 10 ms inter-reply control, all three endpoints completed 32/32 after warmup. First/completion p99 were 1.972/36.817 ms for chain, 3.848/38.853 ms for copy and 2.326/37.143 ms for Tonic. Cancellation was unmeasured.

The high tails varied across roles. In block 1 copy's service p99 was 23.890 ms. In block 3 chain's scheduler lag p99 was 18.832 ms. The report prints both distributions, including rejected cells. The four-CPU shared cgroup registered no throttling during timing. Server CPU 4 and client CPU 1 each hosted two Tokio worker threads. The fixed offered rate limits the throughput comparison and the run does not establish server capacity.

## Endpoint CPU and allocation traffic

Each cell used a fresh pair of processes. Count server thread runtime from Linux schedstat across the entire client lifetime and count client process CPU using getrusage. Subtract matched 512-call totals from 1,024-call totals with the same warmup and divide by 512. This estimates incremental whole-endpoint cost. It includes any differences in setup, warmup or scheduling and is not a direct measured-phase clock.

| Block | Server µs/RPC, chain / copy / Tonic | Client µs/RPC, chain / copy / Tonic |
|---|---|---|
| 1 | incomplete / 94.46 / 59.02 | incomplete / 152.43 / 101.35 |
| 2 | 46.14 / 26.70 / 70.91 | 71.97 / 61.42 / 127.02 |
| 3 | 55.98 / 48.26 / 59.90 | 89.56 / 71.46 / 90.36 |
| 4 | 37.92 / 32.30 / 45.46 | 63.71 / 100.71 / 77.88 |

Copy had a lower estimated server CPU slope in all three complete paired blocks. Client CPU and tail movements were mixed. A separate allocator pass used 128/256 call pairs and counted successful glibc malloc, calloc and realloc entries and requested bytes. This excludes aligned allocation APIs and internal allocator calls. A calibration checked three operations requesting exactly 117 bytes. No allocator hook ran in timing or wire cells.

| Server route | Server calls/RPC (two slopes) | Server requested bytes/RPC | Client calls/RPC | Client requested bytes/RPC |
|---|---|---|---|---|
| Native chain | 17.2 / 17.3 | 22,994 / 23,543 | 13.9 / 13.5 | 12,022 / 11,442 |
| Native copy | 17.3 / 17.2 | 22,463 / 22,997 | 14.5 / 13.6 | 11,549 / 11,980 |
| Tonic | 42.1 / 42.2 | 29,682 / 30,228 | 16.6 / 18.7 | 11,246 / 12,769 |

## Replay

Run `python3 -B report.py` in this directory for the archived 48 cells. It checks endpoint hashes, status and first-response denominators, and displays costs and both small and large timing populations. The four compressed files retain timing, counters, setup identities and peer-received stream hashes. The test-only route patch changes the two copy/chain comparisons. It reads the mode once per native connection. The capacity and prefix calculations keep the original 4,096-byte threshold. No endpoint copies DATA eagerly or waits for a trailer.

The local native fixture took the transport source, native Prost streaming handler, noise fixture and pacing function from `dea4c06a1d353e387face6bcf864925dadac943a`. Its generated messages and stubs came from the existing locked rpc-bench build. It used Rust 1.100.0, opt-level 2, 16 codegen units and previously built release dependencies. It implemented only the tested benchmark route and fixed the transport configuration to the benchmark defaults. The reused pbrs rlib SHA-256 was `eb6ad4cd67d7a98388b92388b1d097043c7465a3449ca838d6fb0b1036ff92fa`. This fixture is not a full release-profile build of that revision. The fixed client and Tonic reference are the same binaries identified in the linked warmed screen. Tonic used 0.14.6, h2 0.4.19 and Prost 0.14.4. This A/B qualifies only the comparison inside the test fixture.

For the standard source replay, point `PACKET` to this directory outside a disposable checkout of `dea4c06`. Use Linux/glibc, CPUs 1 and 4, strace, taskset, protoc, a C compiler and the locked Rust toolchain. Supply the fixed `CLIENT` and `TONIC` from the earlier screen or build them with its linked instructions. In the disposable checkout the following builds the complete rpc-bench role. Its code generation differs from the local fixture. Keep the reference and candidate on the same new binary for the A/B.

```sh
git apply "$PACKET/route.patch"
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target-writer"
cargo build --offline --locked --release --no-default-features --manifest-path rpc-bench/Cargo.toml
SERVER="$CARGO_TARGET_DIR/release/rpc-bench"
out=$(mktemp -d)
cc -std=c11 -Werror -Wall -O2 -shared -fPIC "$PACKET/trace_alloc.c" -o "$out/trace_alloc.so"
cc -std=c11 -Werror -Wall -O0 -fno-builtin "$PACKET/alloc_control.c" -o "$out/check_alloc"
truncate -s 16 "$out/calibration"
PBRS_ALLOC_FILE="$out/calibration" LD_PRELOAD="$out/trace_alloc.so" "$out/check_alloc" "$out/calibration"
for phase in wire control timing alloc; do
  python3 -B "$PACKET/screen.py" "$phase" --repo "$PWD" --client "$CLIENT" --tonic "$TONIC" \
    --server "$SERVER" --full-server-cli --allocator "$out/trace_alloc.so" --out "$out/$phase.json.gz"
done
python3 -B "$PACKET/report.py" --results "$out" --rebuilt
```

For the exact local fixture layout, start with another pristine disposable source tree. `make-fixture.py --source "$FIXTURE" --generated "$BENCH_OUT"` reconstructs the Rust inputs using the benchmark's generated files. The measured SHA-256 values of `grpc.testing.rs` and `grpc/testing/test.pbrs_grpc.rs` were `e5c161157ad793fbfc8ba1d1fb87a1be545d1e63398f1651d4b34f4893584cd1` and `6aa696bebce863b50cd98cac8431250f2ad47a460804d874d3cefe076a1994a8`. The saved `cached-build.py` records the exact scratch build command and Cargo fingerprint selections where the original release cache is available. Set `FIXTURE`, `RUST_SYSROOT` and `RELEASE_BUILD` to the source tree, Rust sysroot and Cargo release/build cache respectively. Run `taskset -c 4 python3 "$PACKET/cached-build.py"`. Give the collector `--server "$FIXTURE/server"` and omit `--full-server-cli`. The recorded binary hashes are checked in the offline report. The complete Cargo replay has not been built in this pass.
