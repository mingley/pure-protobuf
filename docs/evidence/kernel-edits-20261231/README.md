# Editing parsed Google messages

[cd51c093](https://github.com/mingley/pure-protobuf/commit/cd51c093496e60a803c1a5ac35756a1ab6758c82) is Before.
[e6cf9f4c](https://github.com/mingley/pure-protobuf/commit/e6cf9f4cfd6b99e511960013b03315aa34d2c966) is the tested build.
Ten balanced blocks, 300 cases and five implementations ran on one CPU of a
shared four-core x86-64 host on December 31, 2026. C peers used gcc 13.3.

- [CPU samples](kernel.csv.gz), [allocation requests](kernel-alloc.csv) and [versions](kernel-versions.txt)
- Replay with `bash bench/kernel.sh /absolute/new/directory cd51c093`
- Print every case with `python3 bench/tables.py kernel docs/evidence/kernel-edits-20261231/kernel.csv.gz --cases`

## What changed

Before, mutable access decoded a verified message a second time into about
30 small allocations. Values were assembled in pieces and then copied with
wide loads, which waited for the pending stores.

1. Fields and children now share [arena chunks](../../../src/runtime/arena/bump.rs),
   and a [builder](../../../src/runtime/decode/verified.rs) writes each
   value where it stays.
2. Mutable access no longer builds anything by itself. A message keeps its
   frame and [up to eight edited fields](../../../src/runtime/layout/deferred.rs).
   Serializing copies the frame around them. Children opened for edits
   work the same way.

Reading a child or collection after mutable access still builds the whole
tree, as do oneofs and a ninth edit. The second step moves that cost to
the messages that need it. It does not remove it.

## Results

Median CPU ns, including drop. **Edit** parses, changes one field and
serializes. **Child** does the same inside a child, or appends to the
repeated group of GoogleMessage2. **Tree** parses, requests mutable access
and reads a nested field. Ratios are medians of paired runs.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 1,742 | 446.4 | 1,213 | 1,404 | 1,704 | 2.72× |
| GoogleMessage1 proto2 · child | 1,746 | 630.7 | 1,214 | 1,412 | 1,706 | 1.92× |
| GoogleMessage1 proto2 · tree | 1,221 | 973.7 | 482.5 | 713.1 | 922.4 | 0.50× |
| GoogleMessage1 proto3 · edit | 1,701 | 449.4 | 1,272 | 1,443 | 1,740 | 2.82× |
| GoogleMessage1 proto3 · child | 1,694 | 610.9 | 1,264 | 1,433 | 1,747 | 2.07× |
| GoogleMessage1 proto3 · tree | 1,200 | 991.4 | 497.9 | 715.3 | 977.2 | 0.50× |
| GoogleMessage2 · edit | 3,169 | 539.2 | 1,549 | 1,974 | 2,486 | 2.87× |
| GoogleMessage2 · child | 3,305 | 1,393 | 1,604 | 2,021 | 2,594 | 1.15× |
| GoogleMessage2 · tree | 2,261 | 1,444 | 584.3 | 1,061 | 1,383 | 0.40× |
| gRPC request · edit | 996.3 | 246.7 | 570.1 | 624.5 | 972.6 | 2.31× |
| gRPC request · child | 1,020 | 358.2 | 579.1 | 630.9 | 1,034 | 1.62× |
| gRPC request · tree | 774.5 | 789.4 | 293.1 | 376.5 | 634.6 | 0.37× |
| gRPC response · edit | 286.2 | 172.5 | 164.4 | 189.4 | 311.7 | 0.95× |
| gRPC response · child | 286.1 | 244.7 | 161.0 | 184.1 | 317.2 | 0.66× |
| gRPC response · tree | 212.3 | 244.7 | 85.1 | 109.7 | 193.6 | 0.35× |
| Small GoogleMessage1 proto2 · edit | 126.9 | 122.1 | 134.0 | 143.6 | 204.8 | 1.10× |
| Small GoogleMessage1 proto2 · child | 213.8 | 206.8 | 166.5 | 176.0 | 258.1 | 0.81× |
| Small GoogleMessage1 proto2 · tree | 101.8 | 86.5 | 54.8 | 62.9 | 112.0 | 0.63× |
| Small GoogleMessage1 proto3 · edit | 86.5 | 90.7 | 123.7 | 128.9 | 185.2 | 1.36× |
| Small GoogleMessage1 proto3 · child | 162.6 | 163.7 | 161.2 | 166.9 | 242.0 | 0.98× |
| Small GoogleMessage1 proto3 · tree | 63.0 | 63.0 | 51.5 | 54.8 | 98.8 | 0.82× |
| Small GoogleMessage2 · edit | 83.3 | 87.0 | 92.3 | 96.6 | 138.4 | 1.06× |
| Small GoogleMessage2 · child | 281.4 | 303.9 | 133.4 | 140.4 | 261.4 | 0.44× |
| Small GoogleMessage2 · tree | 61.4 | 60.7 | 34.4 | 36.3 | 59.5 | 0.57× |
| Small gRPC request · edit | 95.3 | 95.9 | 57.4 | 62.5 | 115.6 | 0.60× |
| Small gRPC request · child | 143.4 | 163.6 | 84.0 | 87.8 | 203.4 | 0.51× |
| Small gRPC request · tree | 71.6 | 70.4 | 32.1 | 32.7 | 77.5 | 0.46× |
| Small gRPC response · edit | 167.6 | 173.3 | 92.1 | 93.8 | 208.8 | 0.53× |
| Small gRPC response · child | 166.2 | 177.5 | 84.8 | 88.6 | 210.1 | 0.48× |
| Small gRPC response · tree | 110.4 | 114.8 | 46.8 | 47.7 | 109.3 | 0.41× |

FASTTABLE keeps its lead on every tree, three of ten edits and six of ten
child edits. Most of its wins on edits are small messages.

Among all 300 cases, pbrs led FASTTABLE in 249, the other C
build in 256 and Google Rust in 288. Before still won 169, and 88 fell
below 0.95×. The largest
losses are clones of untouched small messages at 4.5 against 2.5 ns, and
deep copies of small gRPC responses at 85.7 against 56.4 ns.

## Correctness

- [20,000 random sequences](../../../src/runtime/layout/deferred/tests.rs) of
  edits, clears, merges, copies and adoptions match the same operations on
  a full tree. Four deliberate mistakes in the new code each failed it.
- Strict Miri passed the runtime's unit tests, 60 of those sequences and
  the kernel integration tests at cede8b12. The final revision changes
  only how an untouched message is cloned.
- [Shared edits](../../../fuzz/kernel/fuzz_targets/kernel.rs) of Google's
  bindings and the native ones agreed on 483,000 fuzz inputs with the
  address sanitizer, after merging e6cf9f4c with main.
- The Miri run found a mistake in step 1. A read-ahead pointer was derived from
  a child's payload, although it may read past it. The bytes were in
  bounds. Commit 77705960 has the mistake and cede8b12 fixes it.
