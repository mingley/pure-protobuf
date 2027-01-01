# The fixed kernel against the default one and C upb

> Tiny messages have changed since. See the [newer study](../kernel-tiny-20270101/).

The [`fixed-kernel` feature](../../upb.md#try-the-next-kernel) gives each field a fixed place in memory and builds
a message while it reads the input. This study asks whether that closes the
gaps that [the default kernel](../kernel-peers-20261231/) has to the newest C upb.

[9b8342f0](https://github.com/mingley/pure-protobuf/commit/9b8342f01ed5959480938541793613fc1f473dcc) is the tested build. Both kernels are from that commit. Eight
implementations ran in sixteen balanced blocks on one CPU of a shared
four-core x86-64 host on January 1, 2027.

- [CPU samples](kernel.csv.gz), [samples of different messages](corpus.csv.gz), [bytes held](held.csv), [allocation requests](kernel-alloc.csv) and [versions](kernel-versions.txt)
- Print the tables with `python3 bench/tables.py kernel docs/evidence/kernel-fixed-20270101/kernel.csv.gz`, and every case with `--cases`

## Results

| Cases ahead of | Fixed kernel | Default kernel |
| --- | ---: | ---: |
| **The best of four C upb builds, per case** | **287 of 310** | 240 |
| Same, plus main with a reused memory block | 258 | 228 |
| Google's Rust crate | 310 | 309 |
| The best C build on 1,000 different messages | 32 of 32 | 22 |

The fixed kernel changes every part of a message 1.5 to 3.2 times as fast as
the best C build. The default kernel lost most of those cases. It pays for
that with **small messages that nobody reads**: the default kernel keeps them
inside their owner, without an allocation, and is up to five times as fast when many stay
alive.

**Best C** is the build that does best against the fixed kernel in that case:
C upb 35.1 with gcc 13.3, or 35.1, 36.2 and `main` with clang 22.1.8 and
link-time optimization. Times are median CPU ns and include dropping the
message. Ratios are medians of ratios within blocks. In the samples, `current`
is the fixed kernel and `base` the default one.

## One message, repeated

**Edit** parses, changes one field and serializes. **All** changes every child
and list and up to nine fields.

| Work | Fixed | Default | Best C | Build | vs default | vs best C |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| GoogleMessage1 proto2 · parse | 254.3 | 426.8 | 616.0 | 35.1 | 1.68× | 2.42× |
| GoogleMessage1 proto2 · edit | 448.7 | 561.6 | 1,559 | 35.1 | 1.25× | 3.47× |
| GoogleMessage1 proto2 · all | 518.6 | 1,462 | 1,537 | 35.1 | 2.82× | 2.97× |
| GoogleMessage1 proto3 · parse | 252.5 | 434.7 | 617.5 | 35.1 | 1.71× | 2.45× |
| GoogleMessage1 proto3 · edit | 442.4 | 570.7 | 1,551 | 35.1 | 1.29× | 3.51× |
| GoogleMessage1 proto3 · all | 486.7 | 1,508 | 1,538 | 35.1 | 3.09× | 3.15× |
| GoogleMessage2 · parse | 466.1 | 475.2 | 850.8 | 35.1 | 1.03× | 1.83× |
| GoogleMessage2 · edit | 690.9 | 619.7 | 2,055 | 36 | 0.90× | 2.97× |
| GoogleMessage2 · all | 883.5 | 2,815 | 2,130 | 36 | 3.18× | 2.41× |
| gRPC request · parse | 158.8 | 189.8 | 352.1 | main | 1.21× | 2.22× |
| gRPC request · edit | 216.2 | 323.8 | 605.9 | main | 1.50× | 2.81× |
| gRPC request · all | 293.3 | 986.9 | 676.4 | main | 3.37× | 2.31× |
| gRPC response · parse | 53.7 | 69.4 | 95.5 | main | 1.30× | 1.78× |
| gRPC response · edit | 91.1 | 209.6 | 196.0 | 36 | 2.30× | 2.15× |
| gRPC response · all | 117.8 | 482.4 | 224.5 | 36 | 4.10× | 1.91× |
| Small GoogleMessage1 proto2 · parse | 39.1 | 27.7 | 68.6 | main | 0.71× | 1.75× |
| Small GoogleMessage1 proto2 · edit | 72.9 | 136.3 | 154.4 | main | 1.87× | 2.12× |
| Small GoogleMessage1 proto2 · all | 125.0 | 476.1 | 324.5 | main | 3.81× | 2.59× |
| Small GoogleMessage1 proto3 · parse | 33.0 | 19.8 | 64.5 | main | 0.60× | 1.96× |
| Small GoogleMessage1 proto3 · edit | 83.5 | 118.2 | 157.2 | 36 | 1.42× | 1.89× |
| Small GoogleMessage1 proto3 · all | 140.1 | 429.3 | 351.9 | 36 | 3.06× | 2.50× |
| Small GoogleMessage2 · parse | 33.7 | 15.8 | 42.8 | main | 0.47× | 1.27× |
| Small GoogleMessage2 · edit | 63.4 | 113.9 | 102.2 | 36 | 1.80× | 1.61× |
| Small GoogleMessage2 · all | 133.5 | 507.2 | 326.8 | 36 | 3.80× | 2.44× |
| Small gRPC request · parse | 32.9 | 21.0 | 38.0 | main | 0.64× | 1.15× |
| Small gRPC request · edit | 61.5 | 120.9 | 71.9 | 36 | 1.97× | 1.17× |
| Small gRPC request · all | 135.8 | 540.0 | 242.4 | 36 | 3.98× | 1.79× |
| Small gRPC response · parse | 41.3 | 28.0 | 54.8 | main | 0.68× | 1.33× |
| Small gRPC response · edit | 74.4 | 148.2 | 111.0 | 36 | 1.99× | 1.49× |
| Small gRPC response · all | 106.2 | 332.6 | 156.4 | 36 | 3.13× | 1.47× |

## A thousand different messages

The [same inputs](../kernel-newer-upb-20261231/#a-thousand-different-messages) as in the earlier study.

| Work | Fixed | Default | Best C | Build | vs default | vs best C |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| GoogleMessage1 proto2 · parse | 378.3 | 578.5 | 800.8 | 35.1 | 1.53× | 2.11× |
| GoogleMessage1 proto2 · parse 1,000, then drop | 469.7 | 618.7 | 995.1 | 35.1 | 1.32× | 2.12× |
| GoogleMessage1 proto2 · change all | 760.8 | 1,744 | 2,076 | 35.1 | 2.29× | 2.72× |
| GoogleMessage1 proto3 · parse | 389.2 | 660.3 | 828.5 | 35.1 | 1.69× | 2.13× |
| GoogleMessage1 proto3 · parse 1,000, then drop | 472.0 | 697.3 | 1,033 | 35.1 | 1.47× | 2.18× |
| GoogleMessage1 proto3 · change all | 761.3 | 1,872 | 2,021 | 35.1 gcc | 2.46× | 2.65× |
| GoogleMessage2 · parse | 470.5 | 499.6 | 836.3 | 35.1 | 1.06× | 1.78× |
| GoogleMessage2 · parse 1,000, then drop | 557.4 | 544.9 | 1,268 | 36 | 0.98× | 2.28× |
| GoogleMessage2 · change all | 904.2 | 2,625 | 2,037 | 36 | 2.90× | 2.25× |
| gRPC request · parse | 164.9 | 192.4 | 314.3 | main | 1.17× | 1.91× |
| gRPC request · parse 1,000, then drop | 208.0 | 214.3 | 450.0 | main | 1.03× | 2.17× |
| gRPC request · change all | 315.1 | 1,001 | 661.5 | main | 3.18× | 2.11× |
| gRPC response · parse | 64.7 | 92.0 | 121.1 | 36 | 1.42× | 1.87× |
| gRPC response · parse 1,000, then drop | 82.5 | 127.3 | 182.7 | 36 | 1.54× | 2.21× |
| gRPC response · change all | 142.7 | 517.9 | 247.4 | 36 | 3.63× | 1.73× |
| gRPC response · build a reply | 130.1 | 643.6 | 194.7 | 35.1 | 4.96× | 1.50× |
| Small GoogleMessage1 proto2 · parse | 41.7 | 32.1 | 85.5 | main | 0.77× | 2.05× |
| Small GoogleMessage1 proto2 · parse 1,000, then drop | 94.5 | 31.9 | 231.0 | main | 0.33× | 2.43× |
| Small GoogleMessage1 proto2 · change all | 127.6 | 501.8 | 357.6 | 35.1 | 3.95× | 2.81× |
| Small GoogleMessage1 proto3 · parse | 37.0 | 20.7 | 67.6 | 35.1 | 0.56× | 1.83× |
| Small GoogleMessage1 proto3 · parse 1,000, then drop | 85.2 | 21.2 | 179.8 | main | 0.25× | 2.11× |
| Small GoogleMessage1 proto3 · change all | 142.8 | 442.0 | 368.8 | 36 | 3.10× | 2.58× |
| Small GoogleMessage2 · parse | 37.4 | 14.8 | 49.2 | 36 | 0.40× | 1.31× |
| Small GoogleMessage2 · parse 1,000, then drop | 86.1 | 16.4 | 93.5 | main | 0.19× | 1.08× |
| Small GoogleMessage2 · change all | 147.9 | 543.1 | 339.9 | 35.1 | 3.67× | 2.31× |
| Small gRPC request · parse | 36.9 | 20.7 | 44.7 | 35.1 | 0.56× | 1.21× |
| Small gRPC request · parse 1,000, then drop | 73.8 | 22.3 | 86.6 | main | 0.30× | 1.17× |
| Small gRPC request · change all | 148.3 | 535.1 | 254.0 | 36 | 3.61× | 1.72× |
| Small gRPC response · parse | 43.1 | 25.3 | 57.0 | main | 0.58× | 1.32× |
| Small gRPC response · parse 1,000, then drop | 79.7 | 26.8 | 102.0 | main | 0.34× | 1.28× |
| Small gRPC response · change all | 116.9 | 326.0 | 158.2 | 36 | 2.79× | 1.35× |
| Small gRPC response · build a reply | 84.7 | 271.7 | 86.0 | 36 | 3.20× | 1.01× |

## Bytes held for each message

What malloc gave out for each of 1,000 live messages, with its own header.
**Changed** is after the changes of **change all**.

| Message | Input | Fixed | Default | C upb main | Fixed, changed | Default, changed | C upb main, changed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 | 383 | 994 | 404 | 1,070 | 1,004 | 3,661 | 1,070 |
| GoogleMessage1 proto3 | 370 | 985 | 391 | 1,070 | 996 | 3,664 | 1,070 |
| GoogleMessage2 | 684 | 2,035 | 689 | 2,331 | 2,288 | 5,566 | 2,331 |
| gRPC request | 113 | 812 | 140 | 901 | 864 | 3,304 | 915 |
| gRPC response | 89 | 374 | 109 | 452 | 588 | 1,020 | 452 |
| Small GoogleMessage1 proto2 | 16 | 470 | 0 | 1,070 | 678 | 1,840 | 1,070 |
| Small GoogleMessage1 proto3 | 7 | 459 | 0 | 888 | 667 | 1,844 | 1,070 |
| Small GoogleMessage2 | 5 | 419 | 0 | 367 | 691 | 1,760 | 1,070 |
| Small gRPC request | 2 | 255 | 0 | 367 | 799 | 2,480 | 367 |
| Small gRPC response | 5 | 283 | 0 | 367 | 555 | 911 | 367 |

A fully changed message holds 26% to 61% of what it does in the default
kernel. A parsed message that nobody changes holds more, because it is fully
built. After a full change, both gRPC responses and the small request hold
more than in C upb.

## What C upb still wins

23 cases, 22 of them by less than 10%:

- **16 scans of parsed lists, two of them with the parse.** Both read a
  pointer and a length from an array. Link-time optimization lets C put the
  accessors into the loop. The default kernel trailed by up to 6 times.
- **Five reads through mutable access after a clone.** The first one copies
  the whole message. The typical gRPC request is the largest loss, at 0.81×.
  There the default kernel copies only the part that is read, and takes about
  a third of the time.
- **Two first edits of lists** with one and four values, by 4% and less.

## What the default kernel still wins

78 of 310 cases, most with small messages:

- Parsing, cloning and forwarding a message of a few bytes: up to 3.2 times.
- Keeping 1,000 small parsed messages alive: 3 to 5 times.
- Parsing lists with long or alternating values: up to 2 times.
- Reading a clone through mutable access: up to 2.8 times.

## Checks

- All 6,540 conformance cases, Google's shared suites and the v4 parity
  suites pass on the fixed kernel, with Rust 1.100. It builds with Rust 1.85.
- The three [kernel fuzzers](../../../fuzz/kernel/Cargo.toml) ran 2.8 million inputs in 90 CPU minutes with
  the address sanitizer, without a finding. An earlier review found
  three memory errors, which are fixed and have tests.
- The repeated list case `interleaved1024` is written in the order of its
  input by the fixed kernel, and by field number by the others.

## Limits

- One host and one full run. The machine changed speed during some cases, so
  trust the ratios over the times, and treat those within 5% as level.
- No Arm, 32-bit or profile-guided timings. pbrs is a normal release build
  without link-time optimization.
- These are kernel costs. They do not say how much faster a gRPC call gets.

## Replay

```sh
python3 -m pip install ziglang==0.17.1
PEERS="python3 -m ziglang cc -target x86_64-linux-gnu.2.39 -mcpu=baseline" \
  bash bench/kernel.sh /absolute/new/directory --fixed-kernel
```
