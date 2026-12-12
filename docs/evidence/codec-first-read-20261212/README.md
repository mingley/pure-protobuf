# What does the first read of a nested protobuf cost?

**Dev-loop measurement, December 12, 2026.** At depth eight, the default
pbrs reader requested 528 bytes across six allocations on its first walk
of an already parsed message. The next walk allocated nothing. Owned pbrs
and Prost had already constructed the children during decode.

The choice matters for applications. On this host the default won the
eight-level root read and the four-level shared-buffer forward. Owned pbrs
reduced the cost of a complete walk including decode and drop, but still
lost to Prost in all six blocks at depths one, four and eight. See the
[storage guide](../../guides/codegen.md#owned-nested-message-fields).

## Costs by operation

Each cell gives **median process CPU in ns · allocation requests / bytes
requested** per operation. Timing and allocation builds ran separately.
The final column is the range of paired Prost CPU divided by default pbrs
CPU. A ratio above 1 favors default pbrs. [Replay](probe.py) also prints
every owned ratio. The measurements cover generated bindings on one host.

| Depth and operation | pbrs default | pbrs owned | Prost 0.14.4 | Prost / default |
| --- | ---: | ---: | ---: | ---: |
| 1 root | 15.74 · 0/0 | 15.50 · 0/0 | 9.71 · 0/0 | 0.580–0.744 |
| 1 first | 0.92 · 0/0 | 0.90 · 0/0 | 1.10 · 0/0 | 0.836–1.883 |
| 1 warm | 0.92 · 0/0 | 1.03 · 0/0 | 0.99 · 0/0 | 0.977–1.103 |
| 1 full | 15.94 · 0/0 | 14.96 · 0/0 | 9.70 · 0/0 | 0.510–0.674 |
| 4 root | 71.62 · 2/120 | 62.90 · 3/72 | 60.74 · 3/48 | 0.810–1.259 |
| 4 first | 114.19 · 2/176 | 2.16 · 0/0 | 2.24 · 0/0 | 0.018–0.023 |
| 4 warm | 3.86 · 0/0 | 2.12 · 0/0 | 2.14 · 0/0 | 0.472–0.616 |
| 4 full | 194.11 · 4/296 | 63.35 · 3/72 | 58.73 · 3/48 | 0.295–0.315 |
| 8 root | 91.71 · 2/136 | 129.00 · 7/168 | 127.84 · 7/112 | 1.338–1.544 |
| 8 first | 296.05 · 6/528 | 4.71 · 0/0 | 4.98 · 0/0 | 0.016–0.018 |
| 8 warm | 12.46 · 0/0 | 4.97 · 0/0 | 4.87 · 0/0 | 0.373–0.563 |
| 8 full | 387.03 · 8/664 | 131.81 · 7/168 | 120.38 · 7/112 | 0.293–0.324 |
| Duplicate child, full | 135.57 · 3/208 | 48.00 · 2/48 | 50.91 · 2/32 | 0.350–0.386 |
| 4 forward | 102.95 · 2/102 | 170.29 · 4/86 | 109.18 · 4/62 | 1.046–1.097 |

- **Root** and **full** include decoding a borrowed slice into an owned
  message, reading the root or summing all values, and dropping the message.
  The [schema](../../../proto/codec_cases.proto) uses a recursive singular
  child. Values descend to one. Wires are 2, 14 and 30 bytes. The duplicate
  overwrites the child value while retaining the earlier grandchild.
- **First** and **warm** traverse batches of 1,024 distinct decoded messages.
  Each record has had zero or one previous walks. Preparation and destruction
  fall outside the measured window. Record layouts and working sets differ.
  Clock reads and loop overhead matter especially for the leaf. Do not sum
  or subtract these timings to estimate an inclusive operation.
- **Forward** clones a shared `Bytes`, decodes, encodes into an owned vector
  without getter calls, sums the bytes and drops the result. The probe checks
  exact wire equality on this canonical fixture. Every case verifies decoded
  values and child presence at each level before timing and checks the batch
  checksum. All inputs here are valid. The [consumer checks](../../../tests/proof/owned_messages/README.md)
  separately exercise validation and merge behavior.

The [individual getter trace](levels.csv) counted one 88-byte request at
each of levels two through seven in the default profile. Reaching the
leaf requested zero bytes. This matches the six requests in the independent
first traversal. [LazyMsg](../../../src/lazy.rs) initializes the parsed child
on access and can allocate storage for its own child. Allocation counts do
not isolate the CPU cost of that step. Next, profile child initialization
and wire windows separately on the recursive and repeated-record corpora.
Keep the [leaf construction control](../codec-nested-20261211/README.md),
duplicate merging and shared forwarding in any candidate comparison.

## Replay or reproduce

From the repository root, Python 3.10+ can check all [336 samples](samples.csv)
and the 21 getter counts without compiling anything.

```sh
python3 -B docs/evidence/codec-first-read-20261212/probe.py
```

To repeat the capture on Linux with Git, Rust, protoc and Python, use a
checkout containing [the measured revision](https://github.com/mingley/pure-protobuf/tree/c0daf5a7a79777b1a077eba0e609ceac3ba1d350).
The [build](build.sh) uses the locked proof consumer, clock, allocation
counters and traversal functions. Only the [driver](stages.rs) changes.

```sh
repo=$PWD
proof=$repo/docs/evidence/codec-first-read-20261212
scratch=$(mktemp -d)
(cd "$scratch" && bash "$proof/build.sh" "$repo" && python3 -B "$proof/probe.py" --run)
```

The run pinned fresh processes to logical CPU 4 of a shared AMD EPYC 9V74
on Linux 6.18.64 with Rust 1.100.0, thin LTO, one codegen unit, protoc 35.1
and Python 3.12.14. The cgroup recorded zero additional throttles. Each
case uses all six peer orders for CPU and two blocks for allocations.
Each process discards eight batches and records 128 timing or four allocation
batches. The Prost run uses the default binary. Requested bytes exclude
allocator overhead and do not measure retained memory. The CSV includes
wall time, with no per-operation latency distribution or RPC results.
