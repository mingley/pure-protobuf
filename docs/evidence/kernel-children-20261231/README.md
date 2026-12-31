# Reading and editing parts of parsed Google messages

[7926ba6b](https://github.com/mingley/pure-protobuf/commit/7926ba6b9effcc8fdec04e616ca1c98bc535d20a) is Before.
[89549979](https://github.com/mingley/pure-protobuf/commit/89549979699d58d3385682f98e5116f1d64f3db4) is the tested build.
Ten balanced blocks, 310 cases and five implementations ran on one CPU of a
shared four-core x86-64 host on December 31, 2026. C peers used gcc 13.3.
This follows the [first deferred edits](../kernel-edits-20261231/).

- [CPU samples](kernel.csv.gz), [allocation requests](kernel-alloc.csv) and [versions](kernel-versions.txt)
- Replay with `bash bench/kernel.sh /absolute/new/directory 7926ba6b`
- Print every case with `python3 bench/tables.py kernel docs/evidence/kernel-children-20261231/kernel.csv.gz --cases`

## What changed

1. Reading one child or list after mutable access builds
   [only that part](../../../src/runtime/layout/deferred.rs). A second one
   still builds the slots of its message. Children of more than 32 bytes
   then stay in the parsed bytes until they are used.
2. Messages of up to 26 bytes [stay deferred](../../../src/runtime/short.rs) too.
3. Values are [created in place](../../../src/runtime/arena/place.rs). Many
   were written in pieces and then copied with one wide load, which waited
   for every piece.

**Tree is no longer a full build.** It parses, requests mutable access and
reads one nested field. pbrs now skips the rest, while upb has decoded
everything. The new **all** case shows the cost without that shortcut. It
sets up to nine fields, changes every child and list, and serializes. Only
the maps of the gRPC request stay untouched.

## Results

Median CPU ns, including drop. **Edit** parses, changes one field and
serializes. **Child** does the same inside a child, or appends to the
repeated group of GoogleMessage2. **Clone tree** clones, requests mutable
access and reads a nested field. Ratios are medians of paired runs.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 481.7 | 400.2 | 1,183 | 1,516 | 1,777 | 2.97× |
| GoogleMessage1 proto2 · child | 689.8 | 544.0 | 1,170 | 1,493 | 1,759 | 2.15× |
| GoogleMessage1 proto2 · all | 1,808 | 1,403 | 1,233 | 1,530 | 1,773 | 0.88× |
| GoogleMessage1 proto2 · tree | 1,041 | 504.7 | 505.2 | 755.5 | 972.4 | 1.00× |
| GoogleMessage1 proto2 · clone tree | 208.1 | 167.0 | 190.7 | 230.4 | 639.9 | 1.14× |
| GoogleMessage1 proto3 · edit | 478.9 | 403.1 | 1,183 | 1,519 | 1,767 | 2.96× |
| GoogleMessage1 proto3 · child | 654.8 | 534.0 | 1,183 | 1,508 | 1,769 | 2.21× |
| GoogleMessage1 proto3 · all | 1,779 | 1,377 | 1,239 | 1,555 | 1,787 | 0.90× |
| GoogleMessage1 proto3 · tree | 1,037 | 509.6 | 508.6 | 766.2 | 1,002 | 1.00× |
| GoogleMessage1 proto3 · clone tree | 208.8 | 167.6 | 215.5 | 254.7 | 671.1 | 1.28× |
| GoogleMessage2 · edit | 555.6 | 484.6 | 1,471 | 2,082 | 2,521 | 3.04× |
| GoogleMessage2 · child | 1,420 | 982.3 | 1,504 | 2,130 | 2,643 | 1.53× |
| GoogleMessage2 · all | 3,003 | 2,771 | 1,615 | 2,190 | 2,793 | 0.58× |
| GoogleMessage2 · tree | 1,447 | 721.4 | 585.6 | 1,109 | 1,396 | 0.81× |
| GoogleMessage2 · clone tree | 720.6 | 327.1 | 462.4 | 519.1 | 1,403 | 1.41× |
| gRPC request · edit | 251.4 | 212.1 | 568.9 | 620.8 | 951.9 | 2.68× |
| gRPC request · child | 390.3 | 340.8 | 571.7 | 629.3 | 1,013 | 1.67× |
| gRPC request · all | 1,538 | 1,095 | 641.3 | 701.3 | 1,131 | 0.59× |
| gRPC request · tree | 786.3 | 191.3 | 298.3 | 372.3 | 607.2 | 1.55× |
| gRPC request · clone tree | 363.8 | 65.0 | 337.9 | 345.4 | 748.5 | 5.19× |
| gRPC response · edit | 172.2 | 137.3 | 166.1 | 194.9 | 299.0 | 1.21× |
| gRPC response · child | 267.3 | 233.3 | 163.3 | 195.5 | 304.4 | 0.70× |
| gRPC response · all | 493.7 | 469.2 | 195.0 | 224.2 | 532.1 | 0.42× |
| gRPC response · tree | 245.2 | 100.9 | 85.6 | 109.1 | 179.8 | 0.85× |
| gRPC response · clone tree | 120.5 | 62.7 | 78.1 | 86.8 | 271.4 | 1.25× |
| Small GoogleMessage1 proto2 · edit | 120.3 | 92.3 | 138.1 | 145.9 | 221.2 | 1.49× |
| Small GoogleMessage1 proto2 · child | 231.4 | 153.3 | 166.8 | 183.0 | 277.2 | 1.09× |
| Small GoogleMessage1 proto2 · all | 436.6 | 506.8 | 292.5 | 314.5 | 421.3 | 0.58× |
| Small GoogleMessage1 proto2 · tree | 89.9 | 59.8 | 54.6 | 63.8 | 120.1 | 0.92× |
| Small GoogleMessage1 proto2 · clone tree | 43.3 | 43.9 | 113.3 | 134.7 | 354.2 | 2.56× |
| Small GoogleMessage1 proto3 · edit | 91.1 | 82.9 | 129.5 | 133.9 | 198.3 | 1.57× |
| Small GoogleMessage1 proto3 · child | 192.3 | 131.6 | 164.5 | 174.2 | 253.8 | 1.25× |
| Small GoogleMessage1 proto3 · all | 398.4 | 443.6 | 315.6 | 344.0 | 441.5 | 0.71× |
| Small GoogleMessage1 proto3 · tree | 63.9 | 47.6 | 52.5 | 54.7 | 103.1 | 1.10× |
| Small GoogleMessage1 proto3 · clone tree | 43.1 | 38.6 | 119.1 | 141.8 | 351.0 | 3.08× |
| Small GoogleMessage2 · edit | 88.0 | 70.3 | 95.0 | 94.5 | 142.1 | 1.35× |
| Small GoogleMessage2 · child | 319.1 | 285.4 | 132.9 | 142.5 | 266.1 | 0.46× |
| Small GoogleMessage2 · all | 555.0 | 617.1 | 288.5 | 330.7 | 518.4 | 0.47× |
| Small GoogleMessage2 · tree | 62.1 | 47.1 | 34.4 | 35.4 | 67.4 | 0.73× |
| Small GoogleMessage2 · clone tree | 44.0 | 38.8 | 73.5 | 78.1 | 241.8 | 1.92× |
| Small gRPC request · edit | 97.8 | 75.4 | 61.0 | 62.6 | 119.2 | 0.81× |
| Small gRPC request · child | 176.6 | 155.5 | 81.0 | 91.6 | 199.8 | 0.52× |
| Small gRPC request · all | 479.8 | 535.2 | 224.9 | 257.8 | 418.1 | 0.42× |
| Small gRPC request · tree | 69.9 | 47.2 | 31.3 | 31.5 | 76.3 | 0.66× |
| Small gRPC request · clone tree | 44.6 | 41.4 | 44.4 | 50.0 | 153.7 | 1.06× |
| Small gRPC response · edit | 173.9 | 94.6 | 92.9 | 98.9 | 202.2 | 0.98× |
| Small gRPC response · child | 192.1 | 184.9 | 84.9 | 92.6 | 202.8 | 0.46× |
| Small gRPC response · all | 342.3 | 405.9 | 133.0 | 145.5 | 455.5 | 0.33× |
| Small gRPC response · tree | 163.3 | 100.4 | 88.6 | 81.5 | 148.2 | 0.88× |
| Small gRPC response · clone tree | 111.2 | 69.7 | 84.6 | 99.5 | 258.9 | 1.21× |

FASTTABLE won every **all** case. It decodes once into slots, while pbrs
checks the input first and builds slots afterwards. It also kept two of ten
edits, four of ten child edits and six of ten trees. Two more trees were
level. pbrs led all ten clones.

Among all 310 cases, pbrs led FASTTABLE in 271, the other C build in 280
and Google Rust in 301. It led Before in 210, and 33 fell below 0.95×:

- Changing every part of a small message slowed by 11 to 19%. The first
  edits go on a list that the slots then replace.
- Serializing an untouched message costs up to 5 ns more, and 12 ns more
  for a list of 1,024 empty values.
- Parsing some lists of 1,024 short values took about 8% longer.
- Clone and read of typical gRPC messages rose from 28 to 37 ns.
- Scans of some repeated strings and bytes slowed by up to 11%, and by
  4 ns for one 8-byte value. Nothing in their reader changed, so code
  placement is a guess.

## Correctness

- [20,000 random sequences](../../../src/runtime/layout/deferred/tests.rs) of
  reads, edits, clears, merges, copies and adoptions match the same
  operations on a full tree. Reads now compare whole children and lists.
  That found a long string which lost its bytes when slots replaced a list
  of edits, before this was committed.
- Threads that read different fields of one message agree on its contents.
- Strict Miri passed the runtime's unit tests and the kernel integration
  tests at e6d197de. The tested build adds only an inlined copy in
  `serialize` and other work from main.
- [Shared edits](../../../fuzz/kernel/fuzz_targets/kernel.rs) of Google's
  bindings and the native ones agreed on 555,501 fuzz inputs with the
  address sanitizer at ed97bdcb.
