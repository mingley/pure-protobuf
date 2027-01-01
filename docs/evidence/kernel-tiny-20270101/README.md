# The fixed kernel with tiny messages kept in their owner

The [first study of the fixed kernel](../kernel-fixed-20270101/) found that it
was up to five times slower than the default one on messages of a few bytes that
nobody reads. Every parse took memory for fields that no one looked at. Now an
[owner](../../../src/kernel/owned.rs) keeps checked input of up to 16 bytes
itself, and builds the message on the first look. This study asks whether that
closes the gap, and what it costs.

[158ded2f](https://github.com/mingley/pure-protobuf/commit/158ded2fde8881f874c0d2620b468533bd19c44f) is the tested build. Both kernels are from that commit. Eight
implementations ran in sixteen balanced blocks on one CPU of a shared
four-core x86-64 host on January 1, 2027.

- [CPU samples](kernel.csv.gz), [samples of different messages](corpus.csv.gz), [bytes held](held.csv), [allocation requests](kernel-alloc.csv) and [versions](kernel-versions.txt)
- Print the tables with `python3 bench/tables.py kernel docs/evidence/kernel-tiny-20270101/kernel.csv.gz`, and every case with `--cases`

## Results

| Cases ahead of | Fixed kernel | Default kernel |
| --- | ---: | ---: |
| **The best of four C upb builds, per case** | **290 of 310** | 239 |
| Same, plus main with a reused memory block | 264 | 228 |
| Google's Rust crate | 310 | 309 |
| The best C build on 1,000 different messages | 32 of 32 | 22 |
| The other pbrs kernel | 243 of 310 | 67 |

**Best C** is the build that does best against the fixed kernel in that case:
C upb 35.1 with gcc 13.3, or 35.1, 36.2 and `main` with clang 22.1.8 and
link-time optimization. Times are median CPU ns and include dropping the
message. Ratios are medians of ratios within blocks. In the samples, `current`
is the fixed kernel and `base` the default one.

## Tiny messages that nobody reads

**Before** is the first study, on the same kind of host. The ratio compares the
two kernels in this run.

| Message | Work | Before | Fixed | Default | vs default |
| --- | --- | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2, 16 bytes | parse | 39.1 | 27.3 | 27.8 | 1.03× |
| GoogleMessage1 proto3, 7 bytes | parse | 33.0 | 20.8 | 19.9 | 0.96× |
| GoogleMessage2, 5 bytes | parse | 33.7 | 22.0 | 16.0 | 0.73× |
| gRPC request, 2 bytes | parse | 32.9 | 21.6 | 21.3 | 0.99× |
| gRPC response, 5 bytes | parse | 41.3 | 28.9 | 28.3 | 0.97× |
| gRPC request, 2 bytes | clone | 17.6 | 2.0 | 6.0 | 3.06× |
| gRPC request, 2 bytes | parse 1,000, then drop | 73.8 | 22.3 | 22.2 | 0.99× |
| gRPC response, 5 bytes | parse 1,000, then drop | 79.7 | 26.2 | 26.5 | 1.02× |

Clones of all five messages are 3.1 to 3.6 times as fast as in the default
kernel. Forwarding takes 0.77 to 1.01 times its speed.

## What it costs

Most programs read their messages. The kernel learns for each message type
whether tiny ones are read, and then builds them at once. That leaves a few
checks on the way:

- Edits and reads of tiny messages take up to 18% longer than in the first
  study. The edits are still 1.5 to 1.8 times as fast as in the default kernel.
- An owner takes 24 bytes instead of 8. Lists and maps of messages still store
  pointers.

<details>
<summary>One message, repeated</summary>

**Edit** parses, changes one field and serializes. **All** changes every child
and list and up to nine fields.

| Work | Fixed | Default | Best C | Build | vs default | vs best C |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| GoogleMessage1 proto2 · parse | 258.1 | 427.5 | 602.1 | 35.1 | 1.65× | 2.34× |
| GoogleMessage1 proto2 · edit | 446.3 | 558.9 | 1,485 | 35.1 | 1.25× | 3.33× |
| GoogleMessage1 proto2 · all | 521.2 | 1,455 | 1,490 | 35.1 | 2.79× | 2.86× |
| GoogleMessage1 proto3 · parse | 258.4 | 436.0 | 611.9 | 35.1 | 1.69× | 2.37× |
| GoogleMessage1 proto3 · edit | 456.6 | 578.2 | 1,475 | 35.1 | 1.26× | 3.21× |
| GoogleMessage1 proto3 · all | 511.1 | 1,526 | 1,487 | 35.1 | 2.98× | 2.92× |
| GoogleMessage2 · parse | 540.5 | 501.6 | 896.8 | 36 | 0.95× | 1.68× |
| GoogleMessage2 · edit | 714.8 | 649.1 | 2,062 | 35.1 | 0.91× | 2.88× |
| GoogleMessage2 · all | 976.2 | 2,884 | 2,114 | 36 | 2.94× | 2.19× |
| gRPC request · parse | 164.5 | 192.8 | 367.1 | main | 1.16× | 2.23× |
| gRPC request · edit | 220.0 | 328.1 | 629.2 | main | 1.50× | 2.88× |
| gRPC request · all | 315.0 | 994.8 | 683.6 | main | 3.14× | 2.17× |
| gRPC response · parse | 57.9 | 70.9 | 95.3 | main | 1.22× | 1.65× |
| gRPC response · edit | 102.1 | 212.1 | 201.9 | 36 | 2.08× | 1.99× |
| gRPC response · all | 127.6 | 494.6 | 227.7 | 36 | 3.90× | 1.79× |
| Small GoogleMessage1 proto2 · parse | 27.3 | 27.8 | 69.8 | main | 1.03× | 2.54× |
| Small GoogleMessage1 proto2 · edit | 78.8 | 136.8 | 154.5 | 36 | 1.74× | 1.95× |
| Small GoogleMessage1 proto2 · all | 136.1 | 476.3 | 325.5 | 36 | 3.50× | 2.39× |
| Small GoogleMessage1 proto3 · parse | 20.8 | 19.9 | 63.8 | main | 0.96× | 3.06× |
| Small GoogleMessage1 proto3 · edit | 78.9 | 118.2 | 149.1 | 35.1 | 1.50× | 1.89× |
| Small GoogleMessage1 proto3 · all | 139.6 | 428.6 | 342.0 | main | 3.07× | 2.45× |
| Small GoogleMessage2 · parse | 22.0 | 16.0 | 43.9 | main | 0.73× | 1.98× |
| Small GoogleMessage2 · edit | 74.4 | 118.2 | 104.6 | main | 1.58× | 1.39× |
| Small GoogleMessage2 · all | 154.5 | 538.8 | 345.5 | main | 3.50× | 2.23× |
| Small gRPC request · parse | 21.6 | 21.3 | 39.9 | main | 0.99× | 1.84× |
| Small gRPC request · edit | 70.7 | 124.7 | 71.3 | 35.1 | 1.76× | 1.01× |
| Small gRPC request · all | 149.9 | 553.8 | 244.3 | 36 | 3.70× | 1.62× |
| Small gRPC response · parse | 28.9 | 28.3 | 55.6 | main | 0.97× | 1.91× |
| Small gRPC response · edit | 81.7 | 149.5 | 113.9 | 36 | 1.84× | 1.40× |
| Small gRPC response · all | 113.1 | 337.7 | 152.4 | 36 | 2.99× | 1.34× |

</details>

<details>
<summary>A thousand different messages</summary>

The [same inputs](../kernel-newer-upb-20261231/#a-thousand-different-messages) as in the earlier studies. Some messages of the small
GoogleMessage1 proto2 are longer than 16 bytes and need memory.

| Work | Fixed | Default | Best C | Build | vs default | vs best C |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| GoogleMessage1 proto2 · parse | 415.7 | 605.8 | 837.8 | 35.1 | 1.47× | 2.02× |
| GoogleMessage1 proto2 · parse 1,000, then drop | 484.4 | 625.8 | 1,029 | 35.1 | 1.30× | 2.12× |
| GoogleMessage1 proto2 · change all | 795.3 | 1,780 | 2,073 | 35.1 | 2.21× | 2.60× |
| GoogleMessage1 proto3 · parse | 400.9 | 665.1 | 832.1 | 35.1 | 1.66× | 2.08× |
| GoogleMessage1 proto3 · parse 1,000, then drop | 484.8 | 713.8 | 1,060 | 35.1 | 1.47× | 2.18× |
| GoogleMessage1 proto3 · change all | 772.7 | 1,879 | 2,024 | 35.1 gcc | 2.43× | 2.62× |
| GoogleMessage2 · parse | 484.2 | 506.0 | 847.6 | 35.1 | 1.04× | 1.75× |
| GoogleMessage2 · parse 1,000, then drop | 557.7 | 547.0 | 1,262 | 36 | 0.98× | 2.25× |
| GoogleMessage2 · change all | 946.3 | 2,627 | 2,014 | 36 | 2.77× | 2.13× |
| gRPC request · parse | 170.6 | 193.5 | 322.7 | main | 1.13× | 1.89× |
| gRPC request · parse 1,000, then drop | 210.0 | 214.5 | 456.0 | main | 1.02× | 2.18× |
| gRPC request · change all | 329.1 | 999.4 | 659.2 | main | 3.04× | 2.00× |
| gRPC response · parse | 66.6 | 91.8 | 123.0 | main | 1.38× | 1.84× |
| gRPC response · parse 1,000, then drop | 81.7 | 127.1 | 180.3 | main | 1.55× | 2.20× |
| gRPC response · change all | 150.6 | 517.8 | 245.5 | 36 | 3.43× | 1.63× |
| gRPC response · build a reply | 137.4 | 644.0 | 196.8 | 35.1 | 4.68× | 1.43× |
| Small GoogleMessage1 proto2 · parse | 40.7 | 33.1 | 91.3 | main | 0.81× | 2.25× |
| Small GoogleMessage1 proto2 · parse 1,000, then drop | 69.2 | 33.2 | 248.8 | 36 | 0.48× | 3.57× |
| Small GoogleMessage1 proto2 · change all | 152.3 | 518.7 | 370.0 | main | 3.40× | 2.43× |
| Small GoogleMessage1 proto3 · parse | 22.5 | 20.8 | 68.3 | main | 0.93× | 3.04× |
| Small GoogleMessage1 proto3 · parse 1,000, then drop | 25.1 | 21.2 | 180.3 | main | 0.85× | 7.21× |
| Small GoogleMessage1 proto3 · change all | 147.9 | 451.7 | 355.6 | 35.1 | 3.04× | 2.40× |
| Small GoogleMessage2 · parse | 21.9 | 15.5 | 50.6 | main | 0.71× | 2.32× |
| Small GoogleMessage2 · parse 1,000, then drop | 20.8 | 16.7 | 94.8 | main | 0.81× | 4.56× |
| Small GoogleMessage2 · change all | 163.8 | 552.9 | 333.2 | 35.1 | 3.36× | 2.03× |
| Small gRPC request · parse | 22.2 | 20.6 | 44.3 | 35.1 | 0.93× | 1.99× |
| Small gRPC request · parse 1,000, then drop | 22.3 | 22.2 | 87.5 | main | 0.99× | 3.94× |
| Small gRPC request · change all | 163.5 | 534.6 | 248.4 | 36 | 3.27× | 1.52× |
| Small gRPC response · parse | 26.5 | 25.2 | 55.9 | main | 0.95× | 2.12× |
| Small gRPC response · parse 1,000, then drop | 26.2 | 26.5 | 99.7 | main | 1.02× | 3.79× |
| Small gRPC response · change all | 121.3 | 326.3 | 151.6 | 36 | 2.69× | 1.25× |
| Small gRPC response · build a reply | 84.0 | 271.2 | 86.6 | 35.1 | 3.23× | 1.03× |

</details>

## What C upb still wins

20 cases, all but three of them by less than 10%:

- **14 scans of parsed lists, two of them with the parse.** Lists of long and
  mixed values lose most, at 0.85×. Link-time optimization lets C put the
  accessors into the loop.
- **Five reads through mutable access after a clone.** The first one copies
  the whole message. The typical gRPC request is the largest loss, at 0.81×.
- **The first edit of a list with one value**, at 0.92×.

## What the default kernel still wins

67 of 310 cases, 45 of them by more than 5%:

- **Reading a tiny message once:** up to 1.9 times as fast, which is at most
  18 ns. It reads the field from the input and builds nothing.
- **Parsing lists of long, mixed or empty values:** up to 2.3 times.
- **Reading a clone through mutable access:** up to 2.7 times, because it copies
  only the part that is read.
- **Memory of parsed messages that nobody changes:** typical messages hold 2.5 to 5.5
  times as much in the fixed kernel, which builds all fields. After a full
  change they hold 27 to 58% of what the default kernel does.

In [held.csv](held.csv) the small messages hold 255 to 469 bytes, because that
driver reads some first. A tiny message that was not read holds no memory
outside its owner. A [test](../../../src/kernel/tests/tiny.rs) checks that.

## Checks

- All 6,540 conformance cases, Google's shared suites and the v4 parity
  suites pass on the fixed kernel, with Rust 1.100. It builds with Rust 1.85.
- New tests cover first looks from several threads, also under Miri.
- The three [kernel fuzzers](../../../fuzz/kernel/Cargo.toml) ran 953,000 inputs in 45 CPU minutes with
  the address sanitizer, without a finding.
- An independent review compared 19 million parses with and without the new
  form and found no difference. It did find four cases in which the kernel
  learned too slowly or not at all. They are fixed and have tests.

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
