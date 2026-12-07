# Materializing the first child on a duplicate field

**Hold the one-line runtime change.** The default generated Rust parser materializes the first child when a singular child field appears again. Its mutable accessor already has exclusive access and checks that its memo cell is empty. Initializing that cell with `MemoCell::from(m)` instead of `inner.parsed.set(m)` eliminated a call to `OnceLock::initialize` in the release Node binary. It improved isolated merges and shared-frame parsing, but parsing and reading a complete borrowed-slice duplicate took more CPU in all four captures. [Measured baseline](https://github.com/mingley/pure-protobuf/tree/84a79e840bca6f58665ed1d275e9dd1063036c75)

| Node operation | Baseline / experiment / Prost CPU, ns | Paired change, separate binaries | Paired change, both implementations linked |
| --- | ---: | ---: | ---: |
| Entire duplicate, slice parse | 100.1 / 101.4 / 26.5 | +3.6%, +8.5% | +6.3%, +9.1% |
| Entire duplicate, slice parse and read | 97.3 / 104.8 / 28.5 | +9.0%, +8.3% | +6.6%, +9.3% |
| Entire duplicate, shared Bytes parse | 118.2 / 103.6 / 37.6 | −10.3%, −15.8% | −8.7%, −8.5% |
| Entire duplicate, shared Bytes parse and read | 117.2 / 106.1 / 39.0 | −8.6%, −9.5% | −6.3%, −4.4% |
| Merge second occurrence into unread child, slice | 40.2 / 34.8 / 9.8 | −13.9%, −13.9% | −13.6%, −11.8% |
| Same merge after reading the child, slice | 20.1 / 19.9 / 9.8 | −0.2%, −0.9% | +1.1%, +0.7% |
| Same merge after mutating the child, slice | 13.5 / 13.5 / 9.9 | −0.1%, +0.3% | 0.0%, +0.1% |

Absolute times pool the two separately linked captures. Percentages are medians of eight paired CPU differences per capture. Each staged merge starts with its own prepared message and verifies the merged field after timing. The complete parse also creates and drops the parent. Slice duplicate parsing requested two allocations and 120 bytes in both pbrs variants and one allocation and 16 bytes in Prost. Allocation counts matched between pbrs variants on all 30 operations. [All 3,960 CPU, wall time, allocation and field-checksum observations](observations.tsv.gz)

Generated callers passed malformed second-occurrence partial state, unknown-field survival, read and mutated children, and public merges with different transient and retained bytes. The existing generated-consumer suite covered recursion, required fields, concurrent getters and clone isolation. The candidate also compiled for the alloc-only `thumbv7em-none-eabi` target. [Consumer controls](driver.patch)

## Parsing and destruction of the private parent

The original binaries repeated the private duplicate parse loss in all eight pairs (+12.8%). In a second generated consumer, parsing 32 private parents into preallocated slots took 89.03 ns each at baseline and 101.16 ns with direct memo initialization (+13.7% paired). Clearing the filled slots took 11.73 and 10.69 ns (−7.8%). The slowdown was observable before message destruction. The corresponding single-child fill moved +1.0%. Shared duplicate fill moved −1.8%. The batch clock and loop control took about 5 ns for fill and 4 ns for clear per slot. The measurements include that overhead. Batch lifetimes differ from the one-at-a-time whole parse. [Lifecycle observations](lifecycle.tsv.gz)

Private parent construction and release took 20.42/20.25 ns, and child handle clone and release took 11.16/11.12 ns. The regular generated merge of the first two-byte scalar child took 15.84 ns at baseline. Calling its prevalidated parser with empty backing took 13.78 ns and produced identical bytes for that scalar. On a nested message with retained shared input the regular merge exposed 32,774 shareable bytes and the empty-backing call exposed zero, even though both serialized identically. The existing wrapper borrows bytes from the retained wire and passes independently mutable backing. A direct move would need to preserve that borrow. The next source to profile is the generated duplicate arm that materializes the first child and immediately merges the second under the live private parent. These timings locate an effect in that combined parse and leave instruction-level causation open. [Generated merge wrapper](https://github.com/mingley/pure-protobuf/blob/84a79e840bca6f58665ed1d275e9dd1063036c75/src/gen_support.rs#L866) · [Duplicate child arm](https://github.com/mingley/pure-protobuf/blob/84a79e840bca6f58665ed1d275e9dd1063036c75/src/codegen/parse.rs#L956)

This follow-up used process CPU on the same host and CPU 4. The cgroup recorded 13 throttling events totaling 4.978 ms across the capture. Run `python3 "$proof/second-occurrence/lifecycle.py"` to print every archived stage. With the scratch prepared by the commands below, add `--work "$scratch" --cpu 4` for the optional fresh comparison. [Measured lifecycle consumer](lifecycle.rs)

## Eager storage and the second merge

A later [generated field comparison](boxed-profile/README.md) measures the existing `boxed(path)` option against the default and Prost on the same inputs, including the cost of reading only the parent and forwarding a shared child. A separate [local fused-merge experiment](fused-merge/README.md) regressed borrowed duplicate parsing in both captures.

## Replay

The parent report reads the complete data using Python alone. The optional fresh run uses the parent harness, Rust 1.100.0, protoc 35.1 and cached, locked dependencies. It rebuilds the native parser, checks exact binding, driver and runtime hashes, then alternates both separately linked executables and both layouts containing the two actual runtime crates. An alternate private Cargo version distinguishes those crates during the same-program link. The first captures ran on Linux CPU 4 on an AMD EPYC 9V74 host with no additional cgroup throttling.

```sh
proof=docs/evidence/native-self-parse-20261207
python3 "$proof/report.py" --data "$proof/second-occurrence/observations.tsv.gz"
scratch=$(mktemp -d)
python3 "$proof/second-occurrence/replay.py" "$scratch" --repo "$PWD" --cpu 4
python3 "$proof/report.py" --data "$scratch/observations.tsv.gz"
```
