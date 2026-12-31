# Different messages, replies and memory

[Newer C upb](../kernel-peers-20261231/) compares the kernel with the
strongest C upb builds on 310 cases that repeat one message. This study adds
work on 1,000 different messages, building a reply, and the bytes that each
live message holds.

[1d393aaf](https://github.com/mingley/pure-protobuf/commit/1d393aafc8e8b846b9e611b6cb38f0fab93bcaa0) is the tested build. Its kernel
is the one from [short lists and small edits](../kernel-short-20261231/).
Fourteen balanced blocks and seven implementations ran on one CPU of a shared
four-core x86-64 host on December 31, 2026.

- [CPU samples](corpus.csv.gz), [bytes held](held.csv) and [versions](kernel-versions.txt)
- Print every case with `python3 bench/tables.py kernel-corpus docs/evidence/kernel-newer-upb-20261231/corpus.csv.gz --cases`

**Result:** pbrs parses different messages 1.2 to 3.3 times as fast as the
best C build, and 1.4 to 8.5 times as fast when 1,000 stay alive. C upb wins
eight of ten cases that change everything, and builds a reply in a third of
the time.

The C builds are 35.1 with gcc 13.3, with and without the fast parser, and
35.1, 36.2 and `main` with clang 22.1.8 and link-time optimization. **Best C**
is the one that does best against pbrs in that case. Ratios are medians of
ratios within blocks. Times are median CPU ns and include dropping the message.

## A thousand different messages

Other studies repeat one message, which suits a branch predictor. These use
1,000 messages made from each fixture by dropping fields and changing numbers
and lengths. **Parse 1,000, then drop** keeps all of them alive first.
**Change all** sets up to nine fields, changes every child and list, and
serializes. **Build a reply** sets the fields of a new response from values held elsewhere, then
serializes it.

| Work | pbrs | 35.1 gcc | Best C | Build | Google | vs best C |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| GoogleMessage1 proto2 · parse | 599.7 | 873.2 | 799.7 | 35.1 | 1,202 | 1.33× |
| GoogleMessage1 proto2 · parse 1,000, then drop | 636.9 | 1,058 | 979.9 | 35.1 | 1,397 | 1.54× |
| GoogleMessage1 proto2 · change all | 1,749 | 2,120 | 2,066 | 35.1 | 2,604 | 1.18× |
| GoogleMessage1 proto3 · parse | 672.3 | 907.3 | 820.4 | 35.1 | 1,244 | 1.22× |
| GoogleMessage1 proto3 · parse 1,000, then drop | 709.3 | 1,142 | 1,043 | 35.1 | 1,486 | 1.47× |
| GoogleMessage1 proto3 · change all | 1,886 | 2,058 | 2,058 | 35.1 gcc | 2,529 | 1.09× |
| GoogleMessage2 · parse | 539.4 | 882.7 | 850.8 | 35.1 | 1,494 | 1.58× |
| GoogleMessage2 · parse 1,000, then drop | 583.7 | 1,390 | 1,333 | 35.1 | 2,082 | 2.28× |
| GoogleMessage2 · change all | 2,656 | 2,240 | 2,031 | 36.2 | 3,358 | 0.76× |
| gRPC request · parse | 196.1 | 443.2 | 324.5 | main | 678.4 | 1.66× |
| gRPC request · parse 1,000, then drop | 218.3 | 589.8 | 465.6 | main | 832.9 | 2.13× |
| gRPC request · change all | 1,019 | 907.9 | 678.8 | main | 1,397 | 0.66× |
| gRPC response · parse | 96.8 | 158.9 | 125.5 | 36.2 | 226.6 | 1.30× |
| gRPC response · parse 1,000, then drop | 132.8 | 224.4 | 188.3 | main | 287.2 | 1.42× |
| gRPC response · change all | 504.7 | 313.9 | 257.5 | 36.2 | 797.7 | 0.51× |
| gRPC response · build a reply | 648.8 | 232.9 | 193.6 | 35.1 | 678.4 | 0.30× |
| Small GoogleMessage1 proto2 · parse | 36.4 | 101.9 | 89.4 | main | 143.4 | 2.48× |
| Small GoogleMessage1 proto2 · parse 1,000, then drop | 34.2 | 247.5 | 226.1 | main | 296.2 | 6.63× |
| Small GoogleMessage1 proto2 · change all | 502.4 | 404.4 | 368.2 | main | 597.9 | 0.73× |
| Small GoogleMessage1 proto3 · parse | 21.2 | 82.3 | 67.6 | 35.1 | 103.8 | 3.20× |
| Small GoogleMessage1 proto3 · parse 1,000, then drop | 21.5 | 200.4 | 182.6 | main | 223.2 | 8.47× |
| Small GoogleMessage1 proto3 · change all | 446.9 | 431.1 | 361.7 | 36.2 | 606.7 | 0.81× |
| Small GoogleMessage2 · parse | 15.3 | 58.2 | 50.7 | main | 79.9 | 3.33× |
| Small GoogleMessage2 · parse 1,000, then drop | 16.8 | 106.2 | 94.1 | main | 124.9 | 5.58× |
| Small GoogleMessage2 · change all | 546.9 | 403.7 | 339.3 | 36.2 | 751.9 | 0.62× |
| Small gRPC request · parse | 20.8 | 54.4 | 45.8 | 35.1 | 73.1 | 2.22× |
| Small gRPC request · parse 1,000, then drop | 21.9 | 100.8 | 88.0 | main | 118.6 | 3.98× |
| Small gRPC request · change all | 531.7 | 323.8 | 258.7 | 36.2 | 583.7 | 0.49× |
| Small gRPC response · parse | 25.2 | 72.6 | 59.9 | main | 97.4 | 2.37× |
| Small gRPC response · parse 1,000, then drop | 26.6 | 118.4 | 101.4 | main | 146.7 | 3.83× |
| Small gRPC response · change all | 314.7 | 196.2 | 159.8 | 36.2 | 650.5 | 0.51× |
| Small gRPC response · build a reply | 269.1 | 114.7 | 88.1 | 35.1 | 607.7 | 0.33× |

pbrs keeps its lead on different messages, and it grows when many are alive.
A parsed pbrs message is still mostly its input, while C upb has built its
tree. So the rows that change everything show the full cost. Building a
reply is the largest gap in this study: C upb does it in a third of the time.

## Bytes held for each message

What malloc gave out for each of the 1,000 live messages, with its own
header. **Changed** is after the changes of **change all**, before serializing. The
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

## A second run of the 310 cases

The same build also ran the 310 cases again, with the driver at that commit
and without the reused memory block. pbrs led the best C build in 238, and in
250 in the [published run](../kernel-peers-20261231/). It again lost every scan
of a parsed list. `bench/tables.py kernel` prints the [samples](kernel.csv.gz).
The [allocation requests](kernel-alloc.csv) are there too.

## Limits

- One host and one full run of the different messages. The machine changed
  speed during some cases, so trust the ratios over the times and treat those
  within 5% as level. The byte counts were identical in two runs.
- The tested commit has its own `bench/kernel/peers.sh`. The current script
  replaced it and pins the same upb commits and clang release. The builds were
  renamed in these files to match it. No sample changed.
- C upb runs with a fresh arena for each message. pbrs keeps up to eight empty
  arenas for each thread.
- The C driver uses upb's table accessors and not generated C code.
