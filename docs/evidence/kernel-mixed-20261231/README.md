# Mixed use, fewer allocations and faster slots

[ed86552c](https://github.com/mingley/pure-protobuf/commit/ed86552c64cba655cc4b98a85c38bae261e6b4c6) is Before.
[0d565e32](https://github.com/mingley/pure-protobuf/commit/0d565e32408ad49644e171cc77139ffcf0bf16ad) is the tested build.
Ten balanced blocks, 310 cases and five implementations ran on one CPU of a
shared four-core x86-64 host on December 31, 2026. C peers used gcc 13.3.
This follows the [one-pass build](../kernel-onepass-20261231/).

- [CPU samples](kernel.csv.gz), [allocation requests](kernel-alloc.csv), [versions](kernel-versions.txt) and [mixed use](mixed.csv.gz)
- Replay with `bash bench/kernel.sh /absolute/new/directory ed86552c`
- Print every case with `python3 bench/tables.py kernel docs/evidence/kernel-mixed-20261231/kernel.csv.gz --cases`

## Programs that forward and change one message type

Each thread guesses whether to build a message's slots while checking it.
The previous study measured only programs that repeat one operation. Here
a program forwards some messages and changes every part of the others, in
random order. CPU ns per message on one thread, medians of six blocks:

| Typical input | Changed fully | No guess | Before | pbrs | pbrs / no guess |
| --- | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 | 10% | 505 | 511 | 505 | 1.00 |
| GoogleMessage1 | 33% | 754 | 900 | 742 | 0.99 |
| GoogleMessage1 | 66% | 1,104 | 1,013 | 1,042 | 0.94 |
| GoogleMessage1 | 90% | 1,341 | 1,055 | 983 | 0.74 |
| GoogleMessage2 | 10% | 679 | 708 | 678 | 1.00 |
| GoogleMessage2 | 33% | 1,198 | 1,679 | 1,180 | 0.99 |
| GoogleMessage2 | 66% | 1,924 | 2,083 | 1,881 | 0.98 |
| GoogleMessage2 | 90% | 2,443 | 2,260 | 1,962 | 0.80 |
| gRPC request | 10% | 269 | 275 | 267 | 1.00 |
| gRPC request | 33% | 480 | 532 | 486 | 1.01 |
| gRPC request | 66% | 777 | 634 | 729 | 0.94 |
| gRPC request | 90% | 982 | 692 | 627 | 0.64 |
| gRPC response | 10% | 107 | 115 | 107 | 1.00 |
| gRPC response | 33% | 199 | 236 | 197 | 0.99 |
| gRPC response | 66% | 327 | 291 | 312 | 0.96 |
| gRPC response | 90% | 409 | 317 | 304 | 0.74 |

The old guess built slots once about a third of recent messages needed
them. That cost up to 40% on one thread. Building early only pays when
more than about half to two thirds of messages need it, so the
[new guess](../../../src/runtime/usage.rs) asks for over three quarters.

- Over all 52 single-thread cases, in even and random order and in runs of
  100, the new guess cost at most 1.6% compared with no guess.
- With four threads, 51 of 52 cases cost at most 3%. One gRPC response
  case had a 17% higher median, with its fastest run 1% slower. Threads
  share this host with other work, and each thread keeps its own guess.
- gRPC messages of which two thirds change fully now lose the gain that
  the old guess gave them there.

"No guess" is the tested source with `return true` in `wants_slots`
replaced by `return std::hint::black_box(false)`. That keeps the code in
place. Dropping it moved other functions, which alone changed typical
GoogleMessage1 by up to 13%. Replay with
`python3 bench/kernel/mixed.py OUT.csv never=BINARY before=BINARY current=BINARY`.

## What else changed

1. Strings and bytes of up to 14 bytes that are added to a list stay in
   their slot. They used to take a vector and a header each.
2. The arena reserves room for all slots of a message at once, and reuses
   its overflow list.
3. A scalar field is [written](../../../src/runtime/encode.rs) with its tag
   in one store.
4. A parsed message is kept in place instead of being returned and copied.

Changing every part of typical GoogleMessage2 takes 12.3 allocation
requests instead of 21.3, and the small one 4.1 instead of 12.1. C upb takes
4.0 and 2.0. gRPC requests take 1.1 and 2.1, where C upb takes 2.0 and 3.0.

## Results

Median CPU ns, including drop. **Edit** parses, changes one field and
serializes. **Child** does the same inside a child, or appends to the
repeated group of GoogleMessage2. **All** changes every child and list and
up to nine fields. **Tree** reads one nested field after requesting mutable
access, and **clone tree** does so on a clone. Ratios are medians of paired
runs.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 444.0 | 450.3 | 1,185 | 1,496 | 1,750 | 2.63× |
| GoogleMessage1 proto2 · child | 601.7 | 602.2 | 1,173 | 1,493 | 1,759 | 1.94× |
| GoogleMessage1 proto2 · all | 1,086 | 1,003 | 1,233 | 1,535 | 1,767 | 1.23× |
| GoogleMessage1 proto2 · tree | 552.2 | 553.8 | 509.2 | 758.1 | 934.7 | 0.92× |
| GoogleMessage1 proto2 · clone tree | 171.8 | 176.2 | 192.9 | 232.4 | 660.2 | 1.09× |
| GoogleMessage1 proto3 · edit | 438.3 | 446.5 | 1,195 | 1,537 | 1,783 | 2.68× |
| GoogleMessage1 proto3 · child | 581.6 | 579.9 | 1,201 | 1,524 | 1,772 | 2.06× |
| GoogleMessage1 proto3 · all | 1,083 | 988.9 | 1,235 | 1,562 | 1,809 | 1.25× |
| GoogleMessage1 proto3 · tree | 557.3 | 547.3 | 506.1 | 766.1 | 987.2 | 0.93× |
| GoogleMessage1 proto3 · clone tree | 170.4 | 177.0 | 215.1 | 260.6 | 691.5 | 1.22× |
| GoogleMessage2 · edit | 498.1 | 487.9 | 1,431 | 2,029 | 2,449 | 2.93× |
| GoogleMessage2 · child | 971.0 | 981.3 | 1,426 | 2,028 | 2,516 | 1.45× |
| GoogleMessage2 · all | 2,228 | 1,969 | 1,582 | 2,141 | 2,754 | 0.81× |
| GoogleMessage2 · tree | 773.7 | 755.0 | 580.8 | 1,092 | 1,369 | 0.77× |
| GoogleMessage2 · clone tree | 323.7 | 325.6 | 453.4 | 501.5 | 1,379 | 1.39× |
| gRPC request · edit | 223.3 | 219.5 | 571.7 | 621.0 | 942.2 | 2.61× |
| gRPC request · child | 359.2 | 337.2 | 577.6 | 631.8 | 1,001 | 1.71× |
| gRPC request · all | 721.6 | 646.3 | 649.7 | 708.6 | 1,128 | 1.00× |
| gRPC request · tree | 194.2 | 194.1 | 299.6 | 378.2 | 594.1 | 1.54× |
| gRPC request · clone tree | 65.7 | 65.6 | 342.2 | 346.2 | 747.7 | 5.21× |
| gRPC response · edit | 136.6 | 134.6 | 165.9 | 195.1 | 309.8 | 1.23× |
| gRPC response · child | 228.3 | 216.1 | 164.1 | 195.5 | 306.3 | 0.76× |
| gRPC response · all | 321.7 | 305.2 | 195.5 | 224.9 | 546.5 | 0.64× |
| gRPC response · tree | 103.0 | 94.9 | 85.8 | 109.6 | 180.3 | 0.90× |
| gRPC response · clone tree | 63.4 | 63.3 | 77.7 | 86.3 | 275.2 | 1.23× |
| Small GoogleMessage1 proto2 · edit | 86.8 | 92.4 | 136.3 | 145.1 | 217.3 | 1.49× |
| Small GoogleMessage1 proto2 · child | 151.8 | 143.0 | 166.2 | 181.5 | 284.5 | 1.16× |
| Small GoogleMessage1 proto2 · all | 408.2 | 322.9 | 288.2 | 311.8 | 426.2 | 0.89× |
| Small GoogleMessage1 proto2 · tree | 100.6 | 91.2 | 100.7 | 108.4 | 179.4 | 1.09× |
| Small GoogleMessage1 proto2 · clone tree | 45.7 | 45.9 | 109.6 | 133.4 | 361.3 | 2.38× |
| Small GoogleMessage1 proto3 · edit | 71.6 | 78.2 | 129.2 | 133.5 | 192.3 | 1.66× |
| Small GoogleMessage1 proto3 · child | 126.1 | 129.8 | 163.6 | 173.6 | 243.6 | 1.26× |
| Small GoogleMessage1 proto3 · all | 363.6 | 295.6 | 315.3 | 344.3 | 426.9 | 1.06× |
| Small GoogleMessage1 proto3 · tree | 44.5 | 43.6 | 52.1 | 54.8 | 102.5 | 1.20× |
| Small GoogleMessage1 proto3 · clone tree | 36.1 | 36.6 | 119.3 | 142.2 | 357.9 | 3.26× |
| Small GoogleMessage2 · edit | 76.7 | 74.7 | 97.9 | 97.4 | 150.9 | 1.32× |
| Small GoogleMessage2 · child | 294.1 | 295.6 | 133.0 | 143.5 | 272.4 | 0.45× |
| Small GoogleMessage2 · all | 536.6 | 392.3 | 287.8 | 330.6 | 524.2 | 0.73× |
| Small GoogleMessage2 · tree | 47.6 | 41.0 | 34.6 | 35.9 | 67.8 | 0.85× |
| Small GoogleMessage2 · clone tree | 38.6 | 38.7 | 73.1 | 77.7 | 246.6 | 1.90× |
| Small gRPC request · edit | 74.0 | 76.4 | 62.5 | 62.9 | 119.6 | 0.81× |
| Small gRPC request · child | 151.4 | 139.0 | 81.3 | 92.8 | 203.0 | 0.59× |
| Small gRPC request · all | 452.5 | 350.8 | 224.4 | 258.8 | 424.2 | 0.64× |
| Small gRPC request · tree | 49.1 | 46.2 | 31.7 | 32.3 | 80.0 | 0.69× |
| Small gRPC request · clone tree | 38.1 | 38.6 | 44.1 | 49.9 | 155.5 | 1.15× |
| Small gRPC response · edit | 94.5 | 94.0 | 92.9 | 99.4 | 205.6 | 0.99× |
| Small gRPC response · child | 181.7 | 165.7 | 84.9 | 92.1 | 205.0 | 0.51× |
| Small gRPC response · all | 263.7 | 220.9 | 135.6 | 145.1 | 460.3 | 0.61× |
| Small gRPC response · tree | 63.9 | 55.8 | 47.2 | 47.7 | 107.4 | 0.86× |
| Small gRPC response · clone tree | 67.4 | 69.0 | 85.7 | 100.5 | 272.0 | 1.24× |

**All** ran 1.05 to 1.36 times as fast as Before in all ten cases. It leads
FASTTABLE in three, both typical GoogleMessage1 inputs and one small one,
and is level on the typical gRPC request at 1.00×. It trails in the other
six, at 0.61× to 0.89×. FASTTABLE also kept two of ten edits, four of ten child
edits and seven of ten trees. pbrs led all ten clones.

Among all 310 cases, pbrs led FASTTABLE in 278, the other C build in 284
and Google Rust in 305. Before led FASTTABLE in 275 in its own run. pbrs led
Before in 174, and 21 fell below 0.95×:

- Scans of lists with values of varied length took 10 to 28% longer. This
  comes from code placement. With functions aligned to 64 bytes in both
  builds they ran 2 to 5% faster, and with 32 bytes between 3% faster and
  2% slower.
- Parsing any list of byte strings costs about 4 ns more, which is 12% for
  a list of one. The other small messages parse about 8 ns faster.
- One-field edits of small GoogleMessage1 cost 6 ns more. With aligned
  functions the proto2 one was between 5% faster and level.
- Serializing small messages costs up to 0.9 ns more, and comparing clones
  of typical GoogleMessage1 up to 14 ns more.

## Correctness

- An early run of this comparison found scans of byte lists up to 2.2 times
  slower. The [read of a list with edits](../../../src/runtime/array.rs) now
  stays out of that loop.
- The library's 1,081 tests, 27 consumer tests and Google's own API suites
  passed on both kernels.
- Strict Miri passed the runtime's unit tests and the kernel integration
  tests at the tested source.
- [Shared edits](../../../fuzz/kernel/fuzz_targets/kernel.rs) of Google's
  bindings and the native ones agreed on 189,962 fuzz inputs with the
  address sanitizer.
