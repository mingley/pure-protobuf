# Short lists and small edits

[8121e577](https://github.com/mingley/pure-protobuf/commit/8121e57706cb5c24ec36ed27f2b728676845eca5) is Before. It has the kernel from
[lists without locks](../kernel-lists-20261231/).
[5c7fd476](https://github.com/mingley/pure-protobuf/commit/5c7fd4764ed32f8be7963b1db7ddcb70bcb5feca) is the tested build.
Ten balanced blocks, 310 cases and five implementations ran on one CPU of a
shared four-core x86-64 host on December 31, 2026. C peers used gcc 13.3.

- [CPU samples](kernel.csv.gz), [a second full run](kernel-repeat.csv.gz), [allocation requests](kernel-alloc.csv) and [versions](kernel-versions.txt)
- Replay with `bash bench/kernel.sh /absolute/new/directory 8121e577`
- Print every case with `python3 bench/tables.py kernel docs/evidence/kernel-short-20261231/kernel.csv.gz --cases`

**Result:** the first edit of a short list got 1.4 to 1.8 times as fast, and
changes inside a child of a small message 1.1 to 1.3 times. That narrowed most gaps to C upb but closed
only two of the 13 it was aimed at. pbrs leads FASTTABLE in 278 of 310 cases,
against 279 in the previous study.

**The peer is C upb v35.1 built with gcc 13.** Newer versions built with
clang are faster. In a preliminary check on another machine, the previous
pbrs kernel led 275 of 310 cases against this peer. Against the best of
several builds for each case, including 36.2 and upb main, it led 231. The
published tables do not cover those builds yet.

## What changed

1. Two short lists that alternate on the wire are gathered in one pass.
   Parsing them takes 2 allocation requests instead of 7, the same as C.
2. The first edit of a list of up to eight values fills its slots in the
   arena, with matching writes and reads. It no longer waits for its own
   smaller writes to reach memory.
3. Small edits do less bookkeeping to record, find and serialize a change.
4. A thread keeps up to [eight empty arenas](../../../src/runtime/arena/spare.rs).
   A message that is added to another one reuses one, so appending to the
   group of small GoogleMessage2 takes 1 request instead of 5.

Building all slots of a small message at once was tried too. It made most
small edits slower, so it was dropped.

## Results

Median CPU ns, including drop. **Edit** parses, changes one field and
serializes. **Child** does the same inside a child, or appends to the
repeated group of GoogleMessage2. **All** changes every child and list and
up to nine fields. **Tree** reads one nested field after requesting mutable
access, and **clone tree** does so on a clone. Ratios are medians of paired
runs.

| Work | Before | pbrs | Fast | C | Google | vs Before | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 543.5 | 486.1 | 1,448 | 1,828 | 2,171 | 1.12× | 2.92× |
| GoogleMessage1 proto2 · child | 1,068 | 875.6 | 1,940 | 2,365 | 2,887 | 1.19× | 2.23× |
| GoogleMessage1 proto2 · all | 1,580 | 1,549 | 1,839 | 2,083 | 2,530 | 1.02× | 1.19× |
| GoogleMessage1 proto2 · tree | 1,001 | 920.5 | 927.3 | 1,290 | 1,603 | 1.09× | 1.01× |
| GoogleMessage1 proto2 · clone tree | 374.9 | 350.1 | 408.7 | 464.5 | 1,169 | 1.08× | 1.18× |
| GoogleMessage1 proto3 · edit | 528.8 | 483.3 | 1,422 | 1,827 | 2,104 | 1.07× | 2.90× |
| GoogleMessage1 proto3 · child | 536.6 | 466.9 | 1,105 | 1,409 | 1,643 | 1.15× | 2.35× |
| GoogleMessage1 proto3 · all | 1,748 | 1,600 | 2,002 | 2,437 | 2,827 | 1.04× | 1.22× |
| GoogleMessage1 proto3 · tree | 657.1 | 585.1 | 606.9 | 907.6 | 1,174 | 1.12× | 1.05× |
| GoogleMessage1 proto3 · clone tree | 228.9 | 196.0 | 255.8 | 310.1 | 848.5 | 1.09× | 1.34× |
| GoogleMessage2 · edit | 941.5 | 819.1 | 2,681 | 3,419 | 4,524 | 1.14× | 3.24× |
| GoogleMessage2 · child | 1,771 | 1,548 | 2,798 | 3,577 | 4,646 | 1.16× | 1.80× |
| GoogleMessage2 · all | 3,556 | 3,543 | 3,041 | 3,879 | 5,055 | 1.01× | 0.86× |
| GoogleMessage2 · tree | 1,234 | 1,056 | 1,049 | 1,732 | 2,218 | 1.15× | 1.00× |
| GoogleMessage2 · clone tree | 605.2 | 523.7 | 929.4 | 1,018 | 2,371 | 1.16× | 1.78× |
| gRPC request · edit | 216.8 | 202.4 | 572.6 | 600.1 | 960.1 | 1.07× | 2.74× |
| gRPC request · child | 393.4 | 364.8 | 670.3 | 729.8 | 1,181 | 1.09× | 1.87× |
| gRPC request · all | 777.8 | 809.5 | 746.7 | 787.9 | 1,236 | 0.96× | 1.00× |
| gRPC request · tree | 380.2 | 365.4 | 618.1 | 635.3 | 987.9 | 1.03× | 1.69× |
| gRPC request · clone tree | 79.9 | 88.4 | 427.6 | 478.5 | 958.1 | 1.00× | 5.22× |
| gRPC response · edit | 151.9 | 149.6 | 198.5 | 231.3 | 371.1 | 1.01× | 1.32× |
| gRPC response · child | 251.3 | 237.8 | 193.8 | 232.5 | 363.5 | 1.06× | 0.82× |
| gRPC response · all | 356.6 | 354.8 | 232.6 | 266.6 | 648.5 | 1.01× | 0.66× |
| gRPC response · tree | 90.7 | 91.0 | 83.3 | 104.9 | 171.0 | 1.00× | 0.91× |
| gRPC response · clone tree | 76.1 | 76.5 | 92.5 | 105.5 | 328.0 | 0.99× | 1.21× |
| Small GoogleMessage1 proto2 · edit | 111.6 | 98.4 | 168.3 | 167.1 | 254.5 | 1.06× | 1.66× |
| Small GoogleMessage1 proto2 · child | 266.0 | 216.4 | 317.0 | 327.9 | 491.3 | 1.23× | 1.46× |
| Small GoogleMessage1 proto2 · all | 342.2 | 351.9 | 313.3 | 334.6 | 459.6 | 0.97× | 0.88× |
| Small GoogleMessage1 proto2 · tree | 102.9 | 103.5 | 105.9 | 114.9 | 200.1 | 0.99× | 1.03× |
| Small GoogleMessage1 proto2 · clone tree | 77.7 | 76.7 | 192.6 | 217.6 | 553.6 | 0.99× | 2.50× |
| Small GoogleMessage1 proto3 · edit | 94.6 | 81.3 | 153.1 | 160.7 | 240.2 | 1.11× | 1.82× |
| Small GoogleMessage1 proto3 · child | 153.5 | 117.6 | 199.0 | 208.9 | 290.8 | 1.31× | 1.69× |
| Small GoogleMessage1 proto3 · all | 343.4 | 346.6 | 373.1 | 412.9 | 508.0 | 0.99× | 1.08× |
| Small GoogleMessage1 proto3 · tree | 51.8 | 52.8 | 63.5 | 65.9 | 127.8 | 0.98× | 1.19× |
| Small GoogleMessage1 proto3 · clone tree | 44.9 | 43.7 | 141.1 | 167.2 | 423.9 | 1.00× | 3.22× |
| Small GoogleMessage2 · edit | 91.1 | 127.3 | 151.5 | 159.9 | 240.2 | 0.96× | 1.24× |
| Small GoogleMessage2 · child | 329.6 | 241.7 | 162.1 | 172.5 | 328.8 | 1.34× | 0.66× |
| Small GoogleMessage2 · all | 358.9 | 373.7 | 312.7 | 355.0 | 573.5 | 0.96× | 0.85× |
| Small GoogleMessage2 · tree | 50.1 | 49.9 | 41.0 | 42.1 | 80.6 | 1.01× | 0.83× |
| Small GoogleMessage2 · clone tree | 64.6 | 65.4 | 125.5 | 109.8 | 322.0 | 1.01× | 1.93× |
| Small gRPC request · edit | 167.3 | 164.6 | 128.2 | 129.3 | 238.6 | 1.01× | 0.78× |
| Small gRPC request · child | 283.8 | 236.6 | 168.5 | 176.3 | 402.8 | 1.20× | 0.71× |
| Small gRPC request · all | 684.1 | 682.1 | 449.1 | 466.4 | 758.8 | 1.01× | 0.66× |
| Small gRPC request · tree | 101.2 | 102.3 | 74.7 | 71.6 | 147.9 | 0.99× | 0.72× |
| Small gRPC request · clone tree | 68.3 | 68.5 | 70.5 | 86.8 | 220.8 | 0.96× | 1.08× |
| Small gRPC response · edit | 84.1 | 77.8 | 87.1 | 92.5 | 193.5 | 1.08× | 1.12× |
| Small gRPC response · child | 191.8 | 171.3 | 100.3 | 109.6 | 242.3 | 1.12× | 0.58× |
| Small gRPC response · all | 278.8 | 324.1 | 155.7 | 207.7 | 564.7 | 1.02× | 0.66× |
| Small gRPC response · tree | 60.3 | 61.7 | 52.0 | 53.5 | 121.4 | 0.99× | 0.87× |
| Small gRPC response · clone tree | 52.6 | 50.2 | 77.1 | 83.5 | 244.1 | 1.03× | 1.42× |

The machine changed speed during both full runs. The ratios compare builds
measured side by side in one block. The times are separate medians, so two of
them can suggest a different ratio, and they are not comparable with other
studies. The second run gave the same picture: pbrs led
FASTTABLE in 280 cases.

pbrs led Before in 205 cases. Seven fell below 0.95× in the first run and
nine in the second. Both builds were measured again with functions aligned
to 64 and 32 bytes:

- Changing every part of small GoogleMessage2 took 4 to 9% longer in every
  run. Serializing two alternating lists of 1,024 took about 19% longer in
  both full runs and 5 to 6% longer with aligned functions.
- Scans of empty and one-value lists moved both ways by up to 25%, which is
  1 to 5 ns. Reads of cloned small messages were 1 to 2 ns slower and
  were not checked with aligned functions.

## What C upb still wins

FASTTABLE leads 32 cases in the first run. Seven of them are within 5%. Shares of time
below come from the [previous study](../kernel-lists-20261231/#what-c-upb-still-wins).

### Changing every part: seven of ten

| Case | Before | pbrs | Fast | vs Before | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: |
| gRPC response | 356.6 | 354.8 | 232.6 | 1.01× | 0.66× |
| Small gRPC request | 684.1 | 682.1 | 449.1 | 1.01× | 0.66× |
| Small gRPC response | 278.8 | 324.1 | 155.7 | 1.02× | 0.66× |
| Small GoogleMessage2 | 358.9 | 373.7 | 312.7 | 0.96× | 0.85× |
| GoogleMessage2 | 3,556 | 3,543 | 3,041 | 1.01× | 0.86× |
| Small GoogleMessage1 proto2 | 342.2 | 351.9 | 313.3 | 0.97× | 0.88× |
| gRPC request | 777.8 | 809.5 | 746.7 | 0.96× | 1.00× |

C upb gives every field a fixed offset, so a setter is one store. pbrs keeps
16-byte tagged slots. A setter looks up the field, clears the old value and
writes the tag, and serializing reads each tag again. Setters and layout
took 21 to 37% on the small messages. This round did not change that.

### Changing one child or field: five of twenty

| Case | Before | pbrs | Fast | vs Before | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small gRPC response · child | 191.8 | 171.3 | 100.3 | 1.12× | 0.58× |
| Small GoogleMessage2 · child | 329.6 | 241.7 | 162.1 | 1.34× | 0.66× |
| Small gRPC request · child | 283.8 | 236.6 | 168.5 | 1.20× | 0.71× |
| Small gRPC request · edit | 167.3 | 164.6 | 128.2 | 1.01× | 0.78× |
| gRPC response · child | 251.3 | 237.8 | 193.8 | 1.06× | 0.82× |

pbrs checks the input, keeps it and records the change beside it. The small
inputs have 3 to 12 bytes, so there is little work to skip. What remains is
spread over the check, the search for the field, the merge and dropping the
arena. No single part stands out.

### Reading one nested field through mutable access: five of ten

| Case | Before | pbrs | Fast | vs Before | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small gRPC request | 101.2 | 102.3 | 74.7 | 0.99× | 0.72× |
| Small GoogleMessage2 | 50.1 | 49.9 | 41.0 | 1.01× | 0.83× |
| Small gRPC response | 60.3 | 61.7 | 52.0 | 0.99× | 0.87× |
| gRPC response | 90.7 | 91.0 | 83.3 | 1.00× | 0.91× |
| GoogleMessage2 | 1,234 | 1,056 | 1,049 | 1.15× | 1.00× |

pbrs checks the whole input first and then decodes the part that is read.
C upb checks and builds in one pass.

### Parsing and editing short lists: six

| Case | Before | pbrs | Fast | vs Before | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: |
| Two lists of 8, alternating · first edit | 987.1 | 684.5 | 384.7 | 1.43× | 0.56× |
| One value · first edit | 109.7 | 70.1 | 44.5 | 1.57× | 0.65× |
| Two lists of 8, alternating · parse | 501.5 | 317.4 | 214.5 | 1.59× | 0.68× |
| Two lists of 8, alternating · parse and scan | 613.7 | 420.6 | 315.3 | 1.47× | 0.74× |
| Four values · first edit | 149.6 | 81.7 | 62.4 | 1.79× | 0.76× |
| Eight values · first edit | 119.0 | 81.0 | 67.3 | 1.46× | 0.83× |

pbrs still checks the values first and gathers them into a shared run, which
is what makes long lists cheap. C writes its final array at once.

These two moved ahead of C:

| Case | Before | pbrs | Fast | vs Before | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: |
| Two lists of 1,024, alternating · first edit | 31,060 | 19,740 | 35,628 | 1.57× | 1.80× |
| Four values · parse | 63.3 | 56.4 | 62.8 | 1.20× | 1.22× |

### Scans and one serialization: nine

| Case | Before | pbrs | Fast | vs Before | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1,024 empty values | 890.9 | 874.3 | 349.2 | 1.02× | 0.39× |
| Empty message | 24.1 | 25.1 | 18.0 | 0.98× | 0.71× |
| 1,024 values of varied length | 4,083 | 4,035 | 3,579 | 0.99× | 0.86× |
| Two such lists, interleaved | 9,359 | 9,418 | 8,783 | 0.97× | 0.93× |
| One value | 21.4 | 22.5 | 21.6 | 0.95× | 0.95× |
| 1,024 values, split | 3,762 | 3,833 | 3,758 | 0.98× | 0.96× |
| Two interleaved lists · serialize | 7,719 | 7,821 | 7,554 | 1.01× | 0.97× |
| 32 long values | 2,447 | 2,392 | 2,389 | 0.99× | 0.99× |
| One 8-byte field | 18.6 | 20.0 | 19.9 | 0.93× | 0.99× |

pbrs finds each value in its run, where C reads a pointer and a length from
an array. Five of these are within 5%, and two of those were wins in the
second run.

### What would close the rest

The largest gaps come from how a decoded message is stored: tagged slots, a
separate check and a shared run per list. Fields at fixed offsets would
address the first group. More special cases for small inputs would mostly
add code.

## Correctness

- All 1,100 library tests, 27 consumer tests and Google's own API suites
  passed on both kernels.
- Strict Miri passed the runtime's unit tests and the kernel integration
  tests, except one unchanged test of the
  [usage guess](../../../src/runtime/usage.rs). It loops 100,000 times and
  did not finish in the time allowed. That file has no unsafe code.
- [Shared edits](../../../fuzz/kernel/fuzz_targets/kernel.rs) of Google's
  bindings and the native ones agreed on 130,028 fuzz inputs with the
  address sanitizer.
