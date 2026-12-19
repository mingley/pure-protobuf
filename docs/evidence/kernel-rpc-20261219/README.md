# Kernel and RPC measurements · December 19, 2026

[Tables](../../benchmarks/README.md) · [Replay](../../benchmarks/running.md) · [Limits](../../benchmark-contract.md)

Linux x86-64, AMD EPYC 9V74, four CPUs of quota. We ran one suite at a
time, with codec measurements on CPU 3 and RPC endpoints on 1–2 and 3–4.
The host was shared. Medians are local estimates. Use the block numbers to
check the direction of each change.

| Files | Comparison |
| --- | --- |
| [Kernel](kernel.csv.gz), [allocations](kernel-alloc.csv), [versions](kernel-versions.txt) | [779b6093](https://github.com/mingley/pure-protobuf/commit/779b6093ae08327239da3fb09d7148b4aa01823d) and [8f51a5d4](https://github.com/mingley/pure-protobuf/commit/8f51a5d4c3ad061fe711199973c7bf81b60507b6). Ten balanced blocks, 280 cases and five implementations. The allocator build runs separately. |
| [Clone check](kernel-clone.csv.gz) | [707e2940](https://github.com/mingley/pure-protobuf/commit/707e2940d8532cd0f8ccd48c90ba9782adf87d4a). Inlining restored small clones. We then changed how the decoder resumes interleaved fields. |
| [First kernel run](kernel-first.csv.gz) | [7b0e0ab8](https://github.com/mingley/pure-protobuf/commit/7b0e0ab8dfffe8e53f615676c52ac6422aecfde9). Isolating scans missed a large regression in small clones. |
| [Fixed](packed/packed.csv), [shuffled](packed/shuffled.csv) | [779b6093](https://github.com/mingley/pure-protobuf/commit/779b6093ae08327239da3fb09d7148b4aa01823d) with and without the [disabled packed change](https://github.com/mingley/pure-protobuf/commit/260afcf18ed2c51462d0ecf38b0ece78a291c4a6). Six blocks, three implementations. `before` is the shipping decoder. |
| [Prost](prost.csv), [native pbrs](pbrs.csv) | [779b6093](https://github.com/mingley/pure-protobuf/commit/779b6093ae08327239da3fb09d7148b4aa01823d) and [707e2940](https://github.com/mingley/pure-protobuf/commit/707e2940d8532cd0f8ccd48c90ba9782adf87d4a). Nine workloads × all nine client/server combinations × six blocks per codec. Tonic always uses Prost. |
| [Endpoint changes](factorial.csv) | The [driver](factorial.py) repeats six Prost workloads in eight blocks. Each native endpoint pair visits each position with each CPU assignment. |
| [Uploads](uploads.csv), [replies](transfers.csv) | Twelve balanced blocks with a fixed Tonic server for uploads or a fixed baseline or Tonic client for replies. The [driver](../recovered-comparison-20261219/fixed.py) checks each run against the process logs. |
| [Scheduled offers](admission.csv) | Four blocks with four RPC pairs and a scheduler-only control each. Two additional positive controls insert a 10 ms reply gap. [Driver](admission.py) and [field definitions](../../../rpc-bench/README.md). |

Untraced scheduled offers with a [native](untraced-native.csv) or
[Tonic](untraced-tonic.csv) client used the previous client binary for both client types and varied
the server. The [driver](../recovered-comparison-20261219/offered.py)
drops the percentile fields for any incomplete cell.

## Correctness

Google v35.1 ran through Edition 2023 with [native pbrs](native.json) at [707e2940](https://github.com/mingley/pure-protobuf/commit/707e2940d8532cd0f8ccd48c90ba9782adf87d4a) and
the Google bindings at [8f51a5d4](https://github.com/mingley/pure-protobuf/commit/8f51a5d4c3ad061fe711199973c7bf81b60507b6). See
[formats](rust-out-formats.json),
[registered binary](rust-out-registered.json) and [unregistered binary](rust-out.json).
The last two skip JSON and text and fail the complete-suite check.
Only the unregistered binary has an unexpected recommended failure,
`RejectInvalidUtf8.String.Extension`. That testee has no metadata for
string extension 133. The [independent controls](extensions/results.csv)
compare parse success and encoded length for 18 inputs in strict JSON,
ignore-unknown JSON and text. They do not check byte identity. Diagnostic
messages from the C++ negative controls are expected.

Run the following at the repository root on Linux with CMake Unix Makefiles
and the pinned compiler. The second command uses the existing C++ build.
After the first run, use `--testee rust-out-formats`, `--testee rust-out-registered`
or `--testee rust-out` with separate `CONFORMANCE_OUTPUT_DIR` values to
reproduce each adapter.

```sh
bash scripts/conformance.sh
bash docs/evidence/kernel-rpc-20261219/extensions/extension.sh
cargo test --locked -p pbrs --test json_text_ext --test dynamic --test json_nested_descriptors
bash bench/kernel.sh "$(mktemp -d)/generated" --test
bash scripts/test-rust-out-shared.sh
cargo test --locked -p pbrs-grpc --lib --test client_upload_flow --test resource_bounds -- --test-threads=1
cargo test --locked --manifest-path rpc-bench/Cargo.toml --bin rpc-bench --test load_shapes
```

The [test correction](https://github.com/mingley/pure-protobuf/commit/04977db0bba4f7480ab662142249a1fcd81ab397)
adjusts the expected payload offset in one new test. The kernel code is
identical to the timed build. Run the following on the corrected revision
to check the new test and both lookup paths.

```sh
PBRS_VARINT_BULK_N=500000 cargo test --locked -p pbrs --lib --test repeated_storage --test upb_kernel
MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-strict-provenance" cargo +nightly miri test --locked -p pbrs --no-default-features --lib runtime::decode::strings::tests
```

## HTTP/2 writer calls

The [probe](send-counts.patch.gz) runs both algorithms in one test binary
at [7b0e0ab8](https://github.com/mingley/pure-protobuf/commit/7b0e0ab8dfffe8e53f615676c52ac6422aecfde9) and checks every received byte. In [the log](send-counts.txt),
`false` uses the old send loop and `true` uses the observed capacity grant.
The next six columns are peer credit, queue limit, application limit,
payload bytes, writes and received chunks. The six counters cover
`capacity_and_limit`, `capacity`, `reserve_capacity`, `poll_capacity`,
`send_data` and `try_send_data`. The last column is their sum. These calls
take a mutex. The probe does not measure contention or elapsed time.

```sh
run=$(mktemp -d)
git worktree add --detach "$run/probe" 7b0e0ab8dfffe8e53f615676c52ac6422aecfde9
gzip -dc docs/evidence/kernel-rpc-20261219/send-counts.patch.gz | git -C "$run/probe" apply
(cd "$run/probe" && cargo test --locked -p pbrs-grpc --lib send_capacity_probe -- --nocapture)
```

## Design references

- [Vectorized VByte Decoding](https://arxiv.org/pdf/1503.07387) uses
  continuation masks to reduce unpredictable branches. Our safe Rust
  experiment packs two groups of eight bytes into one `u128`. Fixed
  and shuffled controls expose the cost when branches are predictable.
  [Stream VByte](https://arxiv.org/pdf/1709.08990) separates control bytes
  on the wire. Protobuf must derive its control mask from the payload.
- [Cornflakes `3.2](https://deeptir18.github.io/papers/cornflakes-sosp.pdf)
  measures the tradeoff between copying and tracking shared segments.
  The split-header test checks sharing only for contiguous payloads
  with bounded visible tails. A separate test checks retained capacity.
- [eRPC `3.2](https://www.usenix.org/system/files/nsdi19-kalia.pdf)
  motivates measuring credit stalls independently of byte copies.
  HTTP/2 window reductions can invalidate a previously observed grant.
  The writer still submits through the flow-controlled queue.
- [TailBench](https://people.csail.mit.edu/sanchez/papers/2016.tailbench.iiswc.pdf)
  describes the bias from waiting for a reply before scheduling new work.
  We keep fixed-rate offers separate from closed-loop throughput and report
  missing calls even when all started calls succeed.
- [Shenango](https://www.usenix.org/system/files/nsdi19-ousterhout.pdf)
  measures queueing to separate scheduling delays from service time.
  Our trace records permit decisions and task starts. It cannot attribute
  a slow RPC to a specific endpoint or establish unloaded latency.
