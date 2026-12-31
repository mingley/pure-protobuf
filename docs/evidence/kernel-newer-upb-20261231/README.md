# Against the strongest C upb

[1d393aaf](https://github.com/mingley/pure-protobuf/commit/1d393aafc8e8b846b9e611b6cb38f0fab93bcaa0) is the tested build. Its kernel
is the one from [short lists and small edits](../kernel-short-20261231/).
Fourteen balanced blocks, 342 cases and seven implementations ran on one CPU
of a shared four-core x86-64 host on December 31, 2026.

- [CPU samples](kernel.csv.gz), [samples with different messages](corpus.csv.gz), [bytes held](held.csv), [allocation requests](kernel-alloc.csv) and [versions](kernel-versions.txt)
- Replay with `CLANG=ziglang bash bench/kernel.sh /absolute/new/directory`
- Print every case with `python3 bench/tables.py kernel docs/evidence/kernel-newer-upb-20261231/kernel.csv.gz --cases`, and the rest with `kernel-corpus` and `corpus.csv.gz`

**Result:** earlier studies compared with upb 35.1 built by gcc 13. Newer
releases and clang 22 are faster, by 1.22 times in the geometric mean of all
cases. Against the best C build of each case pbrs leads in 238 of 310, and
in 270 against the old peer. Parsing and forwarding every record still
leads, by 1.2 to 3.9 times, and so do clones. Reading a parsed list trails in
every case, and changing every part in nine of ten.

## The C builds

| Build | upb | Compiler | Best in | pbrs leads in |
| --- | --- | --- | ---: | ---: |
| C, without the fast parser | 35.1, as shipped in Google's crate | gcc 13.3 `-O3` | 8 | 274 |
| Fast, the peer until now | 35.1 | gcc 13.3 `-O3` | 28 | 270 |
| 35.1 clang | 35.1 | clang 22.1.8 `-O3 -flto` | 61 | 255 |
| 36.2 clang | 36.2 | clang 22.1.8 `-O3 -flto` | 81 | 249 |
| main clang | `e64331e8`, December 31 | clang 22.1.8 `-O3 -flto` | 132 | 246 |
| **Best of these for each case** | | | 310 | **238** |

The parser of 36.2 needs calling conventions that gcc 13 and clang 18 lack.
No version is the best everywhere: 35.1 still parses GoogleMessage1 and
GoogleMessage2 best.

The **best C** build of a case has the lowest median time there. The ratio
is then the median of ratios within blocks. All times below are median CPU ns
and include dropping the message.

## Parse and forward

| Work | pbrs | Fast | Best C | Build | Google | vs best C |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| GoogleMessage1 proto2 · parse | 485.2 | 737.4 | 592.6 | 35.1 clang | 1,137 | 1.24× |
| GoogleMessage1 proto2 · forward | 512.0 | 1,725 | 1,585 | 35.1 clang | 2,313 | 3.10× |
| GoogleMessage1 proto3 · parse | 499.3 | 743.2 | 603.8 | 35.1 clang | 1,208 | 1.23× |
| GoogleMessage1 proto3 · forward | 505.0 | 1,637 | 1,507 | 35.1 clang | 2,125 | 2.99× |
| GoogleMessage2 · parse | 531.6 | 904.9 | 837.1 | 35.1 clang | 1,698 | 1.57× |
| GoogleMessage2 · forward | 565.7 | 2,149 | 2,029 | 35.1 clang | 3,161 | 3.59× |
| gRPC request · parse | 202.0 | 489.8 | 358.6 | main clang | 815.6 | 1.77× |
| gRPC request · forward | 217.9 | 878.2 | 618.2 | main clang | 1,297 | 2.83× |
| gRPC response · parse | 73.1 | 134.3 | 97.8 | main clang | 207.7 | 1.33× |
| gRPC response · forward | 93.8 | 255.5 | 212.1 | 36.2 clang | 376.3 | 2.28× |
| Small GoogleMessage1 proto2 · parse | 29.6 | 83.9 | 73.4 | 35.1 clang | 123.3 | 2.50× |
| Small GoogleMessage1 proto2 · forward | 47.4 | 177.4 | 155.9 | main clang | 281.3 | 3.30× |
| Small GoogleMessage1 proto3 · parse | 20.2 | 81.8 | 66.8 | main clang | 109.1 | 3.33× |
| Small GoogleMessage1 proto3 · forward | 39.6 | 177.5 | 161.4 | 36.2 clang | 261.8 | 3.87× |
| Small GoogleMessage2 · parse | 15.9 | 51.8 | 45.0 | main clang | 93.6 | 2.84× |
| Small GoogleMessage2 · forward | 30.8 | 133.1 | 95.2 | 36.2 clang | 198.2 | 3.10× |
| Small gRPC request · parse | 21.3 | 49.1 | 40.2 | 36.2 clang | 70.6 | 1.92× |
| Small gRPC request · forward | 38.0 | 98.1 | 80.0 | 35.1 clang | 168.2 | 2.11× |
| Small gRPC response · parse | 28.3 | 72.7 | 56.6 | 36.2 clang | 105.4 | 2.00× |
| Small gRPC response · forward | 44.8 | 128.5 | 99.3 | 36.2 clang | 221.8 | 2.22× |

## Change a parsed message

**Edit** parses, changes one field and serializes. **Child** does the same
inside a child, or appends to the repeated group of GoogleMessage2. **All**
changes every child and list and up to nine fields. **Tree** reads one nested
field after requesting mutable access. The C driver now resolves the changed
fields once, as generated C code does. In earlier studies it
searched for them each time.

| Work | pbrs | Fast | Best C | Build | Google | vs best C |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| GoogleMessage1 proto2 · edit | 631.6 | 1,727 | 1,563 | 35.1 clang | 2,294 | 2.48× |
| GoogleMessage1 proto2 · child | 787.4 | 1,696 | 1,557 | 35.1 clang | 2,298 | 1.98× |
| GoogleMessage1 proto2 · all | 1,484 | 1,709 | 1,549 | 35.1 clang | 2,293 | 1.04× |
| GoogleMessage1 proto2 · tree | 721.4 | 710.5 | 580.4 | 35.1 clang | 1,139 | 0.80× |
| GoogleMessage1 proto3 · edit | 616.8 | 1,654 | 1,515 | 35.1 clang | 2,156 | 2.45× |
| GoogleMessage1 proto3 · child | 789.5 | 1,662 | 1,525 | 35.1 clang | 2,170 | 1.93× |
| GoogleMessage1 proto3 · all | 1,546 | 1,701 | 1,529 | 35.1 clang | 2,246 | 0.99× |
| GoogleMessage1 proto3 · tree | 1,518 | 1,575 | 1,379 | 35.1 clang | 2,614 | 0.91× |
| GoogleMessage2 · edit | 672.0 | 2,153 | 2,038 | 35.1 clang | 3,197 | 3.05× |
| GoogleMessage2 · child | 1,279 | 2,217 | 2,095 | 36.2 clang | 3,387 | 1.63× |
| GoogleMessage2 · all | 3,036 | 2,326 | 2,192 | 36.2 clang | 3,928 | 0.75× |
| GoogleMessage2 · tree | 956.3 | 914.9 | 847.3 | 35.1 clang | 1,724 | 0.89× |
| gRPC request · edit | 326.8 | 879.0 | 622.1 | main clang | 1,316 | 1.91× |
| gRPC request · child | 476.1 | 892.7 | 628.3 | main clang | 1,415 | 1.32× |
| gRPC request · all | 1,003 | 967.2 | 693.7 | main clang | 1,546 | 0.70× |
| gRPC request · tree | 275.6 | 490.0 | 357.9 | main clang | 858.0 | 1.30× |
| gRPC response · edit | 211.9 | 262.0 | 208.1 | 36.2 clang | 457.4 | 0.98× |
| gRPC response · child | 346.1 | 263.0 | 210.1 | 36.2 clang | 478.8 | 0.61× |
| gRPC response · all | 478.2 | 290.4 | 237.5 | 36.2 clang | 800.0 | 0.49× |
| gRPC response · tree | 139.9 | 134.3 | 96.1 | main clang | 265.9 | 0.70× |
| Small GoogleMessage1 proto2 · edit | 133.7 | 179.9 | 154.8 | main clang | 292.0 | 1.16× |
| Small GoogleMessage1 proto2 · child | 185.5 | 228.5 | 202.6 | main clang | 362.7 | 1.09× |
| Small GoogleMessage1 proto2 · all | 486.1 | 383.1 | 340.6 | main clang | 586.6 | 0.69× |
| Small GoogleMessage1 proto2 · tree | 81.4 | 83.8 | 73.3 | 35.1 clang | 162.1 | 0.90× |
| Small GoogleMessage1 proto3 · edit | 119.9 | 185.4 | 159.2 | 36.2 clang | 273.2 | 1.34× |
| Small GoogleMessage1 proto3 · child | 166.4 | 229.6 | 206.0 | 36.2 clang | 336.0 | 1.24× |
| Small GoogleMessage1 proto3 · all | 432.5 | 428.1 | 349.2 | 36.2 clang | 595.8 | 0.81× |
| Small GoogleMessage1 proto3 · tree | 133.8 | 145.3 | 121.2 | main clang | 262.8 | 0.93× |
| Small GoogleMessage2 · edit | 110.0 | 145.1 | 102.0 | 36.2 clang | 217.9 | 0.93× |
| Small GoogleMessage2 · child | 306.0 | 217.4 | 182.5 | 36.2 clang | 395.5 | 0.59× |
| Small GoogleMessage2 · all | 509.6 | 387.4 | 327.9 | 36.2 clang | 737.1 | 0.65× |
| Small GoogleMessage2 · tree | 54.1 | 51.6 | 44.5 | main clang | 103.5 | 0.83× |
| Small gRPC request · edit | 126.7 | 96.0 | 72.2 | 36.2 clang | 180.3 | 0.57× |
| Small gRPC request · child | 180.1 | 127.0 | 103.4 | 35.1 clang | 304.0 | 0.57× |
| Small gRPC request · all | 536.8 | 320.4 | 251.0 | main clang | 579.0 | 0.47× |
| Small gRPC request · tree | 67.4 | 48.4 | 39.5 | 36.2 clang | 111.5 | 0.58× |
| Small gRPC response · edit | 143.6 | 144.0 | 111.0 | 36.2 clang | 309.0 | 0.77× |
| Small gRPC response · child | 248.9 | 138.8 | 104.8 | 36.2 clang | 323.7 | 0.42× |
| Small gRPC response · all | 335.8 | 202.2 | 159.1 | 36.2 clang | 684.6 | 0.47× |
| Small gRPC response · tree | 83.4 | 72.0 | 56.2 | 36.2 clang | 151.8 | 0.67× |

## A thousand different messages

The cases above repeat one message, which suits a branch predictor. These use
1,000 messages made from each fixture by dropping fields and changing numbers
and lengths. **Parse 1,000, then drop** keeps all of them alive first.
**Change all** makes the changes of **all** above and serializes. **Build a
reply** sets the fields of a new response from values held elsewhere, then
serializes it.

| Work | pbrs | Fast | Best C | Build | Google | vs best C |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| GoogleMessage1 proto2 · parse | 599.7 | 873.2 | 799.7 | 35.1 clang | 1,202 | 1.33× |
| GoogleMessage1 proto2 · parse 1,000, then drop | 636.9 | 1,058 | 979.9 | 35.1 clang | 1,397 | 1.54× |
| GoogleMessage1 proto2 · change all | 1,749 | 2,120 | 2,066 | 35.1 clang | 2,604 | 1.18× |
| GoogleMessage1 proto3 · parse | 672.3 | 907.3 | 820.4 | 35.1 clang | 1,244 | 1.22× |
| GoogleMessage1 proto3 · parse 1,000, then drop | 709.3 | 1,142 | 1,043 | 35.1 clang | 1,486 | 1.47× |
| GoogleMessage1 proto3 · change all | 1,886 | 2,058 | 2,058 | 35.1 gcc | 2,529 | 1.09× |
| GoogleMessage2 · parse | 539.4 | 882.7 | 850.8 | 35.1 clang | 1,494 | 1.58× |
| GoogleMessage2 · parse 1,000, then drop | 583.7 | 1,390 | 1,333 | 35.1 clang | 2,082 | 2.28× |
| GoogleMessage2 · change all | 2,656 | 2,240 | 2,031 | 36.2 clang | 3,358 | 0.76× |
| gRPC request · parse | 196.1 | 443.2 | 324.5 | main clang | 678.4 | 1.66× |
| gRPC request · parse 1,000, then drop | 218.3 | 589.8 | 465.6 | main clang | 832.9 | 2.13× |
| gRPC request · change all | 1,019 | 907.9 | 678.8 | main clang | 1,397 | 0.66× |
| gRPC response · parse | 96.8 | 158.9 | 125.5 | 36.2 clang | 226.6 | 1.30× |
| gRPC response · parse 1,000, then drop | 132.8 | 224.4 | 188.3 | main clang | 287.2 | 1.42× |
| gRPC response · change all | 504.7 | 313.9 | 257.5 | 36.2 clang | 797.7 | 0.51× |
| gRPC response · build a reply | 648.8 | 232.9 | 193.6 | 35.1 clang | 678.4 | 0.30× |
| Small GoogleMessage1 proto2 · parse | 36.4 | 101.9 | 89.4 | main clang | 143.4 | 2.48× |
| Small GoogleMessage1 proto2 · parse 1,000, then drop | 34.2 | 247.5 | 226.1 | main clang | 296.2 | 6.63× |
| Small GoogleMessage1 proto2 · change all | 502.4 | 404.4 | 368.2 | main clang | 597.9 | 0.73× |
| Small GoogleMessage1 proto3 · parse | 21.2 | 82.3 | 67.6 | 35.1 clang | 103.8 | 3.20× |
| Small GoogleMessage1 proto3 · parse 1,000, then drop | 21.5 | 200.4 | 182.6 | main clang | 223.2 | 8.47× |
| Small GoogleMessage1 proto3 · change all | 446.9 | 431.1 | 361.7 | 36.2 clang | 606.7 | 0.81× |
| Small GoogleMessage2 · parse | 15.3 | 58.2 | 50.7 | main clang | 79.9 | 3.33× |
| Small GoogleMessage2 · parse 1,000, then drop | 16.8 | 106.2 | 94.1 | main clang | 124.9 | 5.58× |
| Small GoogleMessage2 · change all | 546.9 | 403.7 | 339.3 | 36.2 clang | 751.9 | 0.62× |
| Small gRPC request · parse | 20.8 | 54.4 | 45.8 | 35.1 clang | 73.1 | 2.22× |
| Small gRPC request · parse 1,000, then drop | 21.9 | 100.8 | 88.0 | main clang | 118.6 | 3.98× |
| Small gRPC request · change all | 531.7 | 323.8 | 258.7 | 36.2 clang | 583.7 | 0.49× |
| Small gRPC response · parse | 25.2 | 72.6 | 59.9 | main clang | 97.4 | 2.37× |
| Small gRPC response · parse 1,000, then drop | 26.6 | 118.4 | 101.4 | main clang | 146.7 | 3.83× |
| Small gRPC response · change all | 314.7 | 196.2 | 159.8 | 36.2 clang | 650.5 | 0.51× |
| Small gRPC response · build a reply | 269.1 | 114.7 | 88.1 | 35.1 clang | 607.7 | 0.33× |

pbrs keeps its lead on different messages, and it grows when many are alive.
A parsed pbrs message is still mostly its input, while C upb has built its
tree. So the rows that change everything show the full cost. Building a
reply is the largest gap in this study: C upb does it in a third of the time.

## Bytes held for each message

What malloc gave out for each of the 1,000 live messages, with its own
header. **Changed** is after the changes of **all**, before serializing. The
owner that points to the message is not counted.

| Message | Input | pbrs | C upb main | Google | pbrs, changed | C upb main, changed | Google, changed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 | 383 | 404 | 1,070 | 1,102 | 3,661 | 1,070 | 1,102 |
| GoogleMessage1 proto3 | 370 | 391 | 1,070 | 1,102 | 3,664 | 1,070 | 1,102 |
| GoogleMessage2 | 684 | 689 | 2,331 | 2,436 | 5,566 | 2,331 | 3,172 |
| gRPC request | 113 | 140 | 901 | 926 | 3,304 | 915 | 1,308 |
| gRPC response | 89 | 109 | 452 | 453 | 1,020 | 452 | 2,294 |
| Small GoogleMessage1 proto2 | 16 | 0 | 1,070 | 1,102 | 1,840 | 1,070 | 1,102 |
| Small GoogleMessage1 proto3 | 7 | 0 | 888 | 912 | 1,844 | 1,070 | 1,102 |
| Small GoogleMessage2 | 5 | 0 | 367 | 367 | 1,760 | 1,070 | 1,840 |
| Small gRPC request | 2 | 0 | 367 | 367 | 2,480 | 367 | 735 |
| Small gRPC response | 5 | 0 | 367 | 365 | 911 | 367 | 2,205 |

A parsed message holds little more than its input, and the smallest ones fit
in their owner. After a full change it holds 1.6 to 7 times as much as C upb.

## What C upb still wins

| Work | Won by C | Ratios | Largest gap |
| --- | ---: | ---: | --- |
| Read a parsed list | 22 of 22 | 0.19× to 0.90× | `empty` · `scan` |
| Change every part | 9 of 10 | 0.47× to 0.99× | `request_tiny` · `edit_all` |
| Read one nested field through mutable access | 13 of 20 | 0.58× to 0.96× | `request_tiny` · `parse_tree` |
| Change one field or child | 8 of 20 | 0.42× to 0.98× | `response_tiny` · `edit_child` |
| Parse and edit a list | 7 of 18 | 0.48× to 0.96× | `alternate8` · `parse_edit` |
| Parse a list, with or without reading it | 10 of 54 | 0.51× to 1.00× | `alternate8` · `parse_scan` |
| Other | 3 of 166 | 0.91× to 1.00× | `alternate8` · `clone_scan` |

Nine of the 72 are within 5%. The [previous study](../kernel-short-20261231/#what-c-upb-still-wins)
names the cause of each group. Two things are new:

- **Lists.** Every clang build reads a parsed list faster than pbrs, by about a
  fifth on long lists. The gcc builds of the same upb are about level. The benchmark
  adds up each byte it reads, so part of this gap is that loop and not the
  kernel. The rest was not separated.
- **Small messages.** The new builds take 0.7 to 0.9 times as long as the old
  peer on edits of small messages, so gaps there got wider.

## Limits

- One host and one full run. The machine changed speed during some cases, so
  trust the ratios over the times and treat those within 5% as level. The
  byte counts were identical in two runs.
- Rust is built without link-time optimization. C upb gains from it.
- C upb runs with a fresh arena for each message. A program that reuses one
  block would parse small messages faster. pbrs keeps up to eight empty arenas
  for each thread.
- The C driver uses upb's table accessors and not generated C code, whose
  constants could make edits and scans faster still.
