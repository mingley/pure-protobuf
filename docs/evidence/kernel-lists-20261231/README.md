# Lists without locks, and what C upb still wins

[712e7d9d](https://github.com/mingley/pure-protobuf/commit/712e7d9d71a59412ae1f31847a6b698cf37c9b4d) is Before.
[e6925240](https://github.com/mingley/pure-protobuf/commit/e692524065f775525cd2b6e164162ff4f250694a) is the tested build.
Ten balanced blocks, 310 cases and five implementations ran on one CPU of a
shared four-core x86-64 host on December 31, 2026. C peers used gcc 13.3.
This follows [mixed use and fewer allocations](../kernel-mixed-20261231/).

- [CPU samples](kernel.csv.gz), [allocation requests](kernel-alloc.csv) and [versions](kernel-versions.txt)
- Replay with `bash bench/kernel.sh /absolute/new/directory 712e7d9d`
- Print every case with `python3 bench/tables.py kernel docs/evidence/kernel-lists-20261231/kernel.csv.gz --cases`

## What changed

1. [Lists](../../../src/runtime/list.rs) no longer take a lock. Generated
   code already has exclusive access when it edits one. The raw API still
   counts borrows and panics on a conflict.
2. The first slots of a list live in the arena. They move to the heap when
   the list outgrows them.
3. A parsed run of byte strings is written in place instead of being
   returned and copied.

Changing every part of typical GoogleMessage2 takes 3.3 allocation requests
instead of 12.3, and the small one 1.1 instead of 4.1. C upb takes 4.0 and
2.0.

## Results

Median CPU ns, including drop. **Edit** parses, changes one field and
serializes. **Child** does the same inside a child, or appends to the
repeated group of GoogleMessage2. **All** changes every child and list and
up to nine fields. **Tree** reads one nested field after requesting mutable
access, and **clone tree** does so on a clone. Ratios are medians of paired
runs.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 417.8 | 397.0 | 1,165 | 1,481 | 1,735 | 2.93× |
| GoogleMessage1 proto2 · child | 552.4 | 553.3 | 1,167 | 1,487 | 1,749 | 2.11× |
| GoogleMessage1 proto2 · all | 972.7 | 941.9 | 1,228 | 1,514 | 1,764 | 1.30× |
| GoogleMessage1 proto2 · tree | 497.7 | 499.5 | 506.8 | 754.6 | 927.3 | 1.01× |
| GoogleMessage1 proto2 · clone tree | 174.8 | 175.9 | 189.3 | 229.9 | 654.2 | 1.07× |
| GoogleMessage1 proto3 · edit | 392.3 | 393.7 | 1,184 | 1,518 | 1,758 | 3.01× |
| GoogleMessage1 proto3 · child | 529.9 | 535.0 | 1,180 | 1,514 | 1,759 | 2.20× |
| GoogleMessage1 proto3 · all | 959.7 | 958.6 | 1,232 | 1,554 | 1,802 | 1.29× |
| GoogleMessage1 proto3 · tree | 495.2 | 500.2 | 504.7 | 763.4 | 985.7 | 1.01× |
| GoogleMessage1 proto3 · clone tree | 168.5 | 172.2 | 212.3 | 252.5 | 688.3 | 1.24× |
| GoogleMessage2 · edit | 480.6 | 487.7 | 1,466 | 2,083 | 2,516 | 3.02× |
| GoogleMessage2 · child | 977.8 | 964.4 | 1,494 | 2,130 | 2,652 | 1.55× |
| GoogleMessage2 · all | 2,015 | 1,836 | 1,624 | 2,210 | 2,814 | 0.88× |
| GoogleMessage2 · tree | 705.9 | 685.5 | 588.7 | 1,112 | 1,368 | 0.86× |
| GoogleMessage2 · clone tree | 330.8 | 321.9 | 463.3 | 516.2 | 1,418 | 1.44× |
| gRPC request · edit | 207.2 | 219.1 | 571.3 | 620.3 | 942.2 | 2.61× |
| gRPC request · child | 316.3 | 321.9 | 575.8 | 631.1 | 997.1 | 1.79× |
| gRPC request · all | 652.5 | 651.4 | 641.6 | 700.9 | 1,116 | 0.98× |
| gRPC request · tree | 186.0 | 183.3 | 298.8 | 372.8 | 592.4 | 1.63× |
| gRPC request · clone tree | 79.5 | 79.3 | 422.9 | 417.5 | 918.2 | 5.32× |
| gRPC response · edit | 130.0 | 129.8 | 166.1 | 194.9 | 309.5 | 1.28× |
| gRPC response · child | 205.0 | 213.6 | 163.1 | 194.7 | 306.4 | 0.76× |
| gRPC response · all | 291.8 | 301.4 | 195.3 | 225.5 | 545.0 | 0.65× |
| gRPC response · tree | 93.5 | 94.4 | 85.8 | 109.6 | 179.7 | 0.91× |
| gRPC response · clone tree | 62.9 | 63.2 | 77.9 | 86.3 | 274.3 | 1.23× |
| Small GoogleMessage1 proto2 · edit | 95.3 | 92.3 | 136.0 | 145.1 | 217.1 | 1.48× |
| Small GoogleMessage1 proto2 · child | 153.0 | 156.4 | 166.4 | 181.5 | 285.5 | 1.06× |
| Small GoogleMessage1 proto2 · all | 340.6 | 316.8 | 288.1 | 311.8 | 425.3 | 0.91× |
| Small GoogleMessage1 proto2 · tree | 61.9 | 59.2 | 54.2 | 62.6 | 117.0 | 0.92× |
| Small GoogleMessage1 proto2 · clone tree | 49.1 | 45.7 | 109.1 | 133.7 | 359.0 | 2.39× |
| Small GoogleMessage1 proto3 · edit | 80.3 | 77.5 | 128.6 | 133.7 | 192.6 | 1.66× |
| Small GoogleMessage1 proto3 · child | 127.8 | 131.9 | 163.5 | 173.5 | 243.6 | 1.24× |
| Small GoogleMessage1 proto3 · all | 310.7 | 282.5 | 315.6 | 344.2 | 426.5 | 1.12× |
| Small GoogleMessage1 proto3 · tree | 43.8 | 45.6 | 52.2 | 55.0 | 102.2 | 1.14× |
| Small GoogleMessage1 proto3 · clone tree | 39.5 | 39.5 | 119.3 | 142.0 | 355.9 | 3.01× |
| Small GoogleMessage2 · edit | 74.8 | 74.9 | 95.3 | 95.0 | 144.0 | 1.27× |
| Small GoogleMessage2 · child | 290.9 | 279.2 | 131.9 | 142.3 | 270.0 | 0.47× |
| Small GoogleMessage2 · all | 403.6 | 329.8 | 287.3 | 329.4 | 522.2 | 0.87× |
| Small GoogleMessage2 · tree | 40.9 | 41.9 | 34.4 | 35.4 | 68.0 | 0.82× |
| Small GoogleMessage2 · clone tree | 38.3 | 39.0 | 72.8 | 77.7 | 246.8 | 1.87× |
| Small gRPC request · edit | 78.5 | 80.6 | 61.0 | 62.8 | 118.8 | 0.76× |
| Small gRPC request · child | 137.6 | 139.7 | 81.3 | 91.8 | 201.1 | 0.58× |
| Small gRPC request · all | 351.2 | 364.3 | 224.4 | 257.9 | 423.5 | 0.62× |
| Small gRPC request · tree | 51.2 | 46.6 | 31.9 | 32.4 | 80.1 | 0.68× |
| Small gRPC request · clone tree | 43.2 | 40.3 | 44.5 | 49.9 | 155.7 | 1.11× |
| Small gRPC response · edit | 93.8 | 90.8 | 92.6 | 98.4 | 204.9 | 1.02× |
| Small gRPC response · child | 163.3 | 166.2 | 84.5 | 91.8 | 203.2 | 0.51× |
| Small gRPC response · all | 208.5 | 215.0 | 132.7 | 145.0 | 458.4 | 0.62× |
| Small gRPC response · tree | 58.1 | 55.6 | 46.3 | 47.2 | 105.1 | 0.83× |
| Small gRPC response · clone tree | 44.1 | 44.2 | 59.8 | 67.3 | 201.9 | 1.36× |

Changing every part ran 1.22 times as fast as Before on small
GoogleMessage2 and 1.10 times on the typical one. The gRPC messages stayed within 4% of Before.

Among all 310 cases, pbrs led FASTTABLE in 279, the other C build in 285
and Google Rust in 306. pbrs led Before in 191, and 15 fell below 0.95×:

- Parsing two alternating lists took 9 to 13% longer. This comes from
  code placement. With functions aligned to 64 bytes in both builds these
  parses were between level and 3% slower, and with 32 bytes between level
  and 7% faster.
- Reads of clones, clones of one-value lists and forwarding small
  messages cost up to 2 ns more. The clone of a one-value list stayed
  slower with aligned functions.
- One-field edits of the typical gRPC request took 12 ns more.

## What C upb still wins

FASTTABLE leads 31 cases. Four of them are within 5%. Shares below are of
pbrs's own CPU samples, taken with `perf` on the tested build. They show
where time goes, not what a change would save. The small inputs have 3 to
12 bytes and the typical ones 103 to 911.

### Changing every part: seven of ten

| Case | pbrs | Fast | vs Fast |
| --- | ---: | ---: | ---: |
| Small gRPC request | 364.3 | 224.4 | 0.62× |
| Small gRPC response | 215.0 | 132.7 | 0.62× |
| gRPC response | 301.4 | 195.3 | 0.65× |
| Small GoogleMessage2 | 329.8 | 287.3 | 0.87× |
| GoogleMessage2 | 1,836 | 1,624 | 0.88× |
| Small GoogleMessage1 proto2 | 316.8 | 288.1 | 0.91× |
| gRPC request | 651.4 | 641.6 | 0.98× |

C upb gives every field a fixed offset, so a setter is one store. pbrs keeps
16-byte tagged slots. A setter looks up the field, clears the old value and
writes the tag. Setters and layout take 21 to 37% on the small messages and
the typical response. Serializing takes another 11 to 31%, because it reads
the tag of each slot again.

Typical GoogleMessage2 differs. Building its slots takes 32%, serializing
22% and checking the input 10%.

### Changing one child or field: five of twenty

| Case | pbrs | Fast | vs Fast |
| --- | ---: | ---: | ---: |
| Small GoogleMessage2 · child | 279.2 | 131.9 | 0.47× |
| Small gRPC response · child | 166.2 | 84.5 | 0.51× |
| Small gRPC request · child | 139.7 | 81.3 | 0.58× |
| gRPC response · child | 213.6 | 163.1 | 0.76× |
| Small gRPC request · edit | 80.6 | 61.0 | 0.76× |

pbrs keeps the parsed input and records the change beside it, then merges
both when serializing. On large messages that skips most of the work. On
the small messages, which have 3 to 5 bytes here, there is little to skip, and recording, finding
and merging the change costs more than building everything. Appending to the
group of small GoogleMessage2 also takes 5 allocation requests, where C
takes 2.

### Reading one nested field through mutable access: six of ten

| Case | pbrs | Fast | vs Fast |
| --- | ---: | ---: | ---: |
| Small gRPC request | 46.6 | 31.9 | 0.68× |
| Small GoogleMessage2 | 41.9 | 34.4 | 0.82× |
| Small gRPC response | 55.6 | 46.3 | 0.83× |
| GoogleMessage2 | 685.5 | 588.7 | 0.86× |
| gRPC response | 94.4 | 85.8 | 0.91× |
| Small GoogleMessage1 proto2 | 59.2 | 54.2 | 0.92× |

pbrs checks the whole input first and then decodes the part that is read.
C upb checks and builds in one pass. The check takes 18 to 64% here, most on
typical GoogleMessage2.

### Parsing and editing short lists of byte strings: eight

| Case | pbrs | Fast | vs Fast |
| --- | ---: | ---: | ---: |
| Two lists of 8, alternating · first edit | 493.6 | 190.4 | 0.39× |
| Two lists of 8, alternating · parse | 460.5 | 190.6 | 0.41× |
| Two lists of 8, alternating · parse and scan | 522.9 | 259.5 | 0.50× |
| Two lists of 1,024, alternating · first edit | 17,730 | 17,729 | 1.00× |
| One value · first edit | 92.9 | 37.1 | 0.40× |
| Four values · first edit | 126.3 | 52.1 | 0.41× |
| Eight values · first edit | 129.6 | 71.3 | 0.55× |
| Four values · parse | 51.6 | 49.3 | 0.96× |

pbrs keeps a parsed list as one shared run, which makes long lists cheap.
Two short lists that alternate break each run after one value, so pbrs
collects the pieces and takes 7 allocation requests, where C takes 2. A
first edit turns the run into slots, which C already has. That fixed cost
shows on lists of up to eight values.

### Scans: five

| Case | pbrs | Fast | vs Fast |
| --- | ---: | ---: | ---: |
| 1,024 empty values | 775.9 | 303.0 | 0.39× |
| Empty message | 11.9 | 8.7 | 0.72× |
| 1,024 values of varied length | 3,160 | 2,520 | 0.80× |
| Two such lists, interleaved | 5,985 | 5,079 | 0.85× |
| One 4,096-byte field | 548.0 | 545.4 | 1.00× |

pbrs picks the storage form and finds each value in its run, where C reads
a pointer and a length from an array. Empty values have no bytes to add up
that would hide this cost. Values of varied length need an index lookup
each. An empty message costs 3 ns more, because each getter asks the parsed
input for an absent field. All but the 4,096-byte tie also showed with
aligned functions. On lists of equal, nonempty values pbrs leads.

## Correctness

- All 1,089 library tests, 27 consumer tests and Google's own API suites
  passed on both kernels.
- Strict Miri passed the runtime's unit tests and the kernel integration
  tests at the tested source.
- [Shared edits](../../../fuzz/kernel/fuzz_targets/kernel.rs) of Google's
  bindings and the native ones agreed on 170,453 fuzz inputs with the
  address sanitizer.
