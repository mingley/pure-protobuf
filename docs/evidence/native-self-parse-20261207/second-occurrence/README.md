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

Generated callers passed malformed second-occurrence partial state, unknown-field survival, read and mutated children, and public merges with different transient and retained bytes. The existing generated-consumer suite covered recursion, required fields, concurrent getters and clone isolation. The candidate also compiled for the alloc-only `thumbv7em-none-eabi` target. An independent next measurement should separate constructing and dropping the private parent from the first child's decode, including the retained `Wire` clone in `MergeBytes::merge_prevalidated`. The current timing isolates a cost in the mutable accessor and leaves the cause of the whole-slice regression open. [Consumer controls](driver.patch)

## Replay

The parent report reads the complete data using Python alone. The optional fresh run uses the parent harness, Rust 1.100.0, protoc 35.1 and cached, locked dependencies. It rebuilds the native parser, checks exact binding, driver and runtime hashes, then alternates both separately linked executables and both layouts containing the two actual runtime crates. An alternate private Cargo version distinguishes those crates during the same-program link. The first captures ran on Linux CPU 4 on an AMD EPYC 9V74 host with no additional cgroup throttling.

```sh
proof=docs/evidence/native-self-parse-20261207
python3 "$proof/report.py" --data "$proof/second-occurrence/observations.tsv.gz"
scratch=$(mktemp -d)
python3 "$proof/second-occurrence/replay.py" "$scratch" --repo "$PWD" --cpu 4
python3 "$proof/report.py" --data "$scratch/observations.tsv.gz"
```
