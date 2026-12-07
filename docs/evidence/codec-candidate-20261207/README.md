# Candidate codec survey against Prost and Google’s Rust/upb API

At `9b3b337`, pbrs reached **2× Prost on 13 of 140 fixture-and-operation
pairs in all three processes**. Each process measured the same 28 fixtures,
including the separately labelled handwritten and generated Person cases.
For each fixture, speedup is Prost’s median time divided by pbrs’s median time
for the same operation. A ratio of exactly 2 qualifies.
[Measured source](https://github.com/mingley/pure-protobuf/commit/9b3b3377510308e7a9838d18788765a36aaaaf6b) · [Survey harness](../../../tonic-bench/src/main.rs)

| Operation | Process 1 | Process 2 | Process 3 | Met 2× in all three | Fixtures meeting 2× in all three |
| --- | ---: | ---: | ---: | ---: | --- |
| First encode after parse | 5 | 5 | 5 | 5 | `map_8`, `nest_d4`, `nest_d8`, `packed_256`, `person_generated` |
| Repeated encode | 3 | 4 | 3 | 2 | `packed_16`, `packed_256` |
| Owned decode | 3 | 3 | 3 | 3 | `packed_16`, `packed_256`, `rpc_sparse` |
| Decode and full read | 2 | 2 | 2 | 2 | `packed_256`, `rpc_sparse` |
| Fresh construction | 1 | 1 | 1 | 1 | `rpc_sparse` |

The operation changes the result even on the same message. For `packed_16`,
pbrs reached 2.10–2.15× Prost on owned decode and 0.127–0.136× on fresh
construction. Reading all fields of `nest_d4` reached 0.270–0.331× Prost.
The four mutation rows in each raw report measure a separate workload and
are excluded from the 140 pairs.

## Decoding the sparse RPC path

The 11-byte `rpc_sparse_path` message contains only the path `/v1/items`.
The harness marks it, `nest_d8`, `oneof_err` and `headers_1` as holdouts.
All four are included above. The path has since been used to tune inline
strings, so it no longer serves as an independent holdout for that change.
[Inline string experiment](../inline-string-cpu-20261207/README.md)

| Process | pbrs ns | Prost ns | Google Rust/upb ns | Prost / pbrs | Rust/upb / pbrs |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 43.402 | 44.687 | 60.629 | 1.030× | 1.397× |
| 2 | 42.720 | 52.673 | 58.458 | 1.233× | 1.368× |
| 3 | 43.259 | 46.714 | 58.864 | 1.080× | 1.361× |

This owned decode beat both peers in all three processes and fell short of
2× Prost and 1.5× the Rust/upb API. The v0.2.2 survey recorded a sparse-path
loss to Rust/upb on two other hosts. Source and machine differences prevent
attributing the change between those surveys to a particular optimization.
Direct upb C and generated C++ kernel qualification require separate runs.
[Earlier release survey](../../benchmarks/release-v0.2.2.md#owned-message-codecs)

## Conditions and replay

Three fresh processes ran the same release executable on logical CPU 4 of
one shared AMD EPYC 9V74, Linux 6.18.64, using Rust 1.100.0 and protoc 35.1.
The lockfile pins Prost 0.14.4 and Google’s `protobuf 4.35.1-release` Rust API
over upb. All three encoders returned owned output, allocation counters were
off, and codec samples ran sequentially in fixed order. CPU cgroup throttling
increased by zero events in processes 1 and 2 and by one event (789 µs) in
process 3. These observations cover the public message APIs on this host.
[Build, executable and raw-sample hashes](build-and-runs.json) · [Benchmark lockfile](https://github.com/mingley/pure-protobuf/blob/9b3b3377510308e7a9838d18788765a36aaaaf6b/tonic-bench/Cargo.lock)

From the repository root, replay the original per-process goal report and
verify the hashes of the decompressed samples before recomputing the shared
fixtures and sparse-path ratios.

```sh
evidence=docs/evidence/codec-candidate-20261207
for run in 1 2 3; do
  gzip -dc "$evidence/raw-$run.json.gz" | python3 -B tonic-bench/summary.py /dev/stdin --prost-target 2 --losses
done
python3 -B "$evidence/replay.py"
```
