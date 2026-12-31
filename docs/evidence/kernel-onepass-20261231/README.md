# Checking and building Google messages in one pass

[e147dd75](https://github.com/mingley/pure-protobuf/commit/e147dd7529970b21fc77faa24e96d74093f2712a) is Before.
[4ccf23da](https://github.com/mingley/pure-protobuf/commit/4ccf23da2df99e01017386e1fa8460e15fd460c5) is the tested build.
Ten balanced blocks, 310 cases and five implementations ran on one CPU of a
shared four-core x86-64 host on December 31, 2026. C peers used gcc 13.3.
This follows [reads and edits of parts](../kernel-children-20261231/), which
describes the cases.

- [CPU samples](kernel.csv.gz), [allocation requests](kernel-alloc.csv) and [versions](kernel-versions.txt)
- Replay with `bash bench/kernel.sh /absolute/new/directory e147dd75`
- Print every case with `python3 bench/tables.py kernel docs/evidence/kernel-onepass-20261231/kernel.csv.gz --cases`

## What changed

1. A parsed message keeps its checked bytes, because most programs forward
   it or change little. One that changes every part then read the input
   twice. Each thread now [remembers](../../../src/runtime/usage.rs) whether
   recent messages of a type ended up with slots. If more than about a third
   did, the next ones are [checked and built in one pass](../../../src/runtime/decode/verified.rs).
   Every sixteenth message is deferred anyway, to notice a change.
2. Strings of up to 14 bytes are read into registers and written to their
   field once.

**The guess suits steady work.** Each benchmark process repeats one
operation, so these results show the guess when it is right. After a program
stops changing whole messages, up to about 64 more of that type are built
without need. Programs that mix both uses of one type were not measured.
A wrong guess costs time and does not change results.

## Results

Median CPU ns, including drop. **Edit** parses, changes one field and
serializes. **Child** does the same inside a child, or appends to the
repeated group of GoogleMessage2. **All** changes every child and list and
up to nine fields. **Tree** reads one nested field after requesting mutable
access, and **clone tree** does so on a clone. Ratios are medians of paired
runs.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 464.5 | 385.0 | 1,173 | 1,495 | 1,762 | 3.04× |
| GoogleMessage1 proto2 · child | 617.4 | 542.6 | 1,171 | 1,481 | 1,766 | 2.15× |
| GoogleMessage1 proto2 · all | 1,459 | 1,062 | 1,231 | 1,514 | 1,772 | 1.16× |
| GoogleMessage1 proto2 · tree | 549.7 | 488.3 | 505.8 | 754.8 | 975.7 | 1.04× |
| GoogleMessage1 proto2 · clone tree | 169.5 | 169.3 | 190.3 | 230.6 | 639.3 | 1.13× |
| GoogleMessage1 proto3 · edit | 447.1 | 389.6 | 1,198 | 1,523 | 1,769 | 3.06× |
| GoogleMessage1 proto3 · child | 596.3 | 532.5 | 1,186 | 1,519 | 1,771 | 2.23× |
| GoogleMessage1 proto3 · all | 1,454 | 1,050 | 1,234 | 1,562 | 1,805 | 1.18× |
| GoogleMessage1 proto3 · tree | 562.9 | 505.2 | 517.6 | 768.6 | 1,004 | 1.03× |
| GoogleMessage1 proto3 · clone tree | 170.0 | 167.4 | 215.6 | 258.9 | 674.4 | 1.29× |
| GoogleMessage2 · edit | 486.1 | 487.2 | 1,471 | 2,094 | 2,543 | 3.03× |
| GoogleMessage2 · child | 1,030 | 973.5 | 1,504 | 2,140 | 2,654 | 1.54× |
| GoogleMessage2 · all | 2,863 | 2,273 | 1,623 | 2,197 | 2,808 | 0.72× |
| GoogleMessage2 · tree | 773.5 | 712.0 | 591.5 | 1,107 | 1,406 | 0.83× |
| GoogleMessage2 · clone tree | 325.1 | 331.4 | 464.1 | 516.6 | 1,400 | 1.40× |
| gRPC request · edit | 228.7 | 214.3 | 574.7 | 625.5 | 957.9 | 2.67× |
| gRPC request · child | 355.8 | 334.6 | 573.6 | 629.5 | 1,013 | 1.71× |
| gRPC request · all | 1,101 | 705.9 | 640.2 | 702.0 | 1,126 | 0.91× |
| gRPC request · tree | 195.0 | 189.7 | 301.2 | 373.0 | 612.8 | 1.59× |
| gRPC request · clone tree | 65.8 | 65.4 | 338.9 | 345.6 | 763.5 | 5.17× |
| gRPC response · edit | 140.2 | 131.8 | 167.0 | 195.0 | 299.2 | 1.27× |
| gRPC response · child | 235.2 | 226.4 | 163.1 | 195.7 | 303.7 | 0.72× |
| gRPC response · all | 473.9 | 320.1 | 195.4 | 224.6 | 533.7 | 0.61× |
| gRPC response · tree | 102.5 | 101.9 | 85.5 | 108.8 | 179.6 | 0.84× |
| gRPC response · clone tree | 63.3 | 62.2 | 78.0 | 85.6 | 271.1 | 1.25× |
| Small GoogleMessage1 proto2 · edit | 89.5 | 86.2 | 136.5 | 145.7 | 220.9 | 1.58× |
| Small GoogleMessage1 proto2 · child | 244.5 | 238.3 | 281.6 | 287.9 | 440.2 | 1.18× |
| Small GoogleMessage1 proto2 · all | 494.1 | 409.7 | 289.8 | 312.4 | 419.9 | 0.71× |
| Small GoogleMessage1 proto2 · tree | 54.8 | 56.6 | 54.6 | 62.6 | 117.4 | 0.96× |
| Small GoogleMessage1 proto2 · clone tree | 41.6 | 41.7 | 109.1 | 134.5 | 350.7 | 2.61× |
| Small GoogleMessage1 proto3 · edit | 76.0 | 72.3 | 129.6 | 133.5 | 198.6 | 1.79× |
| Small GoogleMessage1 proto3 · child | 131.0 | 122.3 | 165.3 | 173.8 | 253.8 | 1.34× |
| Small GoogleMessage1 proto3 · all | 441.2 | 375.8 | 315.8 | 345.9 | 441.7 | 0.84× |
| Small GoogleMessage1 proto3 · tree | 43.4 | 43.7 | 53.0 | 54.5 | 103.2 | 1.21× |
| Small GoogleMessage1 proto3 · clone tree | 36.7 | 36.5 | 118.7 | 143.5 | 349.9 | 3.24× |
| Small GoogleMessage2 · edit | 71.9 | 69.9 | 94.7 | 95.1 | 142.2 | 1.36× |
| Small GoogleMessage2 · child | 285.9 | 292.1 | 132.3 | 143.2 | 266.2 | 0.45× |
| Small GoogleMessage2 · all | 611.7 | 544.1 | 287.7 | 330.0 | 518.5 | 0.53× |
| Small GoogleMessage2 · tree | 47.2 | 47.4 | 34.3 | 35.3 | 67.3 | 0.72× |
| Small GoogleMessage2 · clone tree | 39.4 | 38.7 | 74.4 | 77.8 | 241.7 | 1.92× |
| Small gRPC request · edit | 73.9 | 74.6 | 61.4 | 62.6 | 119.2 | 0.82× |
| Small gRPC request · child | 158.5 | 146.9 | 81.2 | 91.7 | 199.5 | 0.55× |
| Small gRPC request · all | 536.6 | 445.8 | 224.4 | 258.3 | 418.8 | 0.50× |
| Small gRPC request · tree | 48.4 | 49.3 | 32.0 | 32.6 | 78.3 | 0.65× |
| Small gRPC request · clone tree | 39.6 | 38.5 | 44.2 | 50.0 | 154.2 | 1.15× |
| Small gRPC response · edit | 97.7 | 89.8 | 92.7 | 98.6 | 201.5 | 1.03× |
| Small gRPC response · child | 185.8 | 173.3 | 84.6 | 91.8 | 202.0 | 0.49× |
| Small gRPC response · all | 411.3 | 253.0 | 133.1 | 145.3 | 456.1 | 0.53× |
| Small gRPC response · tree | 62.0 | 62.3 | 46.2 | 47.3 | 105.4 | 0.74× |
| Small gRPC response · clone tree | 43.9 | 43.2 | 59.6 | 67.3 | 202.7 | 1.38× |

**All** ran 1.13 to 1.63 times as fast as Before in all ten cases. It now leads
FASTTABLE on both typical GoogleMessage1 inputs and trails in the other
eight, at 0.50× to 0.91×. FASTTABLE also kept one of ten edits, four of ten
child edits and six of ten trees. pbrs led all ten clones.

Among all 310 cases, pbrs led FASTTABLE in 275, the other C build in 281
and Google Rust in 302. It led Before in 173, and eight fell below 0.95×:

- Parsing 1,024 strings that alternate in length took 7% longer, also when
  followed by a scan or an edit.
- Serializing one 8-byte value took 0.9 ns more.
- Scans of 1,024 strings with split lengths slowed by about 6%.
- Parsing small messages costs up to 0.9 ns more, for the lookup of the
  guess.

Parse times of larger messages depend on where the linker puts the check.
With functions aligned to 64 bytes in both builds, GoogleMessage2 parsed in
413.5 ns before and 415.3 ns after. With 32 bytes it took 371.3 and 376.7 ns.

## Correctness

- [80,000 valid and damaged inputs](../../../src/runtime/layout/deferred/tests.rs)
  show that the one-pass build accepts all that the check accepts, and that
  each result matches the ordinary reader. This found a tag with wire type
  seven that would have written outside the slots, before it was published.
- Strict Miri passed the runtime's unit tests and the kernel integration
  tests at the tested source.
- [Shared edits](../../../fuzz/kernel/fuzz_targets/kernel.rs) of Google's
  bindings and the native ones agreed on 333,488 fuzz inputs with the
  address sanitizer. That build differs from the tested one by a pair of
  parentheses.
