# Native messages against Prost and C upb · December 31, 2026

[Replay](replay.sh) · [Samples](samples.csv) · [Driver](compare.py) · [Binary hashes](binaries.sha256)

Before is [7926ba6b](https://github.com/mingley/pure-protobuf/commit/7926ba6b).
pbrs is [c67513d3](https://github.com/mingley/pure-protobuf/commit/c67513d3), the
next commit. The timed binaries came from the same two versions of the `pbrs`
crate, before a rebase over changes to `pbrs-grpc` only. Peers are Prost
0.14.4 and C upb from the [pinned protobuf release](../../../third_party/protobuf),
built with and without FASTTABLE. Eight randomized blocks ran on one core of
a shared Intel Xeon virtual machine (family 6, model 207) with glibc malloc.

## Changes

- Reading an aligned fixed-width field borrows its bytes. It used to copy
  every value into a vector.
- A run of strings or bytes takes all references to its parent buffer in one
  update and returns them together. Long strings share the parent when they
  fill at least half of it.
- Reading a nested message no longer counts a reference to its parent, and
  publishes the child with one compare-exchange.

## Findings

pbrs led Prost on the median of 35 of 36 parses, 32 of 36 full reads and 35
of 36 round trips. The largest gains over Before:

- A parse and read of 1 MiB of `fixed64` is 6.04× faster, and of 5 MiB 1.69×.
  Both are level with C upb or ahead of it.
- Parsing 64 byte strings is 2.83× faster, 2.79× Prost.
- Reading eight nested levels is 1.41× faster.

pbrs still loses these comparisons:

- **Reading nested messages** reaches 0.72× Prost at 8 levels and 0.64× at 64.
  Each lazy child has its own allocation next to the parsed value.
- **Lists of records** (`orders_128`) parse at 0.54× FASTTABLE and 0.68× C upb,
  which allocate from an arena. pbrs leads Prost by 1.82×.
- **Building small messages** trails Prost on 11 of 22 inputs, by up to 2.1×
  on `rpc_sparse`.
- **Copying a 1 MiB payload** through parse and serialize reaches 0.36× C upb.
  With the glibc trim and mmap thresholds raised, a separate run took 110 µs
  against 123 for C upb, down from 317. The cost is returning pages to the
  kernel after each drop.
- **An empty message** round trips in about 12 ns against 4 for Prost.

Some work got slower than Before. A three-byte string parses in 22 ns against
20. The median full read of `rpc_sparse` fell to 0.88× and the round trip of
`scalars` to 0.86×. Both were level in an earlier run of the same change on
an older base, so repeat them before acting on them.

## Retained memory

Live heap bytes after parsing a list, then after keeping only one value:

| Values × bytes | Before | pbrs | Before, one kept | pbrs, one kept |
| --- | ---: | ---: | ---: | ---: |
| 8 × 36 strings | 728 | 728 | 320 | 320 |
| 64 × 40 strings | 5,656 | 5,800 | 40 | 2,704 |
| 64 × 100 strings | 9,496 | 9,640 | 100 | 6,544 |
| 64 × 1,000 strings | 68,120 | 67,304 | 1,016 | 64,208 |

A list now makes 3 allocations instead of 66. In return, one string kept from
a long list holds the buffer of the whole list. Copy it into a `String` to
release the rest.

The timings cover one Intel host. AMD and Arm still need a run.

## Every case

CPU ns per message, including drop. Speedups are medians of paired ratios, so
they can differ from the ratio of the displayed columns. `build` sets every
field and serializes. For C upb it includes a deep clone of the message.

| Input | Work | Before | pbrs | Prost | C upb | FASTTABLE | vs before | vs Prost | vs C upb | vs FASTTABLE |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| empty | parse_owned | 8.0 | 8.0 | 5.8 | 66.0 | 66.2 | 1.02× | 0.72× | 8.27× | 8.04× |
| empty | read_all | 4.7 | 4.3 | 3.8 | 39.8 | 40.7 | 1.16× | 0.87× | 9.64× | 10.13× |
| empty | round_trip | 13.0 | 12.8 | 4.2 | 50.3 | 51.7 | 1.00× | 0.32× | 3.91× | 4.02× |
| scalars | parse_owned | 31.4 | 31.5 | 49.3 | 90.8 | 55.6 | 1.00× | 1.56× | 2.88× | 1.76× |
| scalars | read_all | 31.5 | 32.0 | 49.0 | 126.6 | 86.2 | 0.98× | 1.51× | 3.92× | 2.66× |
| scalars | round_trip | 52.8 | 61.5 | 68.8 | 162.6 | 114.9 | 0.86× | 1.12× | 2.64× | 1.87× |
| name_3 | parse_owned | 20.4 | 22.2 | 38.8 | 65.8 | 60.2 | 0.91× | 1.75× | 2.96× | 2.69× |
| name_3 | read_all | 21.9 | 22.5 | 41.0 | 76.1 | 70.7 | 0.93× | 1.82× | 3.34× | 3.12× |
| name_3 | round_trip | 35.1 | 37.9 | 52.5 | 96.8 | 89.0 | 0.94× | 1.39× | 2.56× | 2.36× |
| name_23 | parse_owned | 29.2 | 30.2 | 62.3 | 96.3 | 96.2 | 0.95× | 2.05× | 3.19× | 3.19× |
| name_23 | read_all | 36.0 | 37.3 | 70.5 | 123.3 | 121.4 | 0.96× | 1.90× | 3.32× | 3.27× |
| name_23 | round_trip | 53.2 | 54.6 | 87.5 | 153.9 | 153.1 | 0.97× | 1.59× | 2.81× | 2.79× |
| name_31 | parse_owned | 28.4 | 28.5 | 46.5 | 62.5 | 59.2 | 1.00× | 1.63× | 2.19× | 2.08× |
| name_31 | read_all | 28.5 | 30.2 | 52.9 | 73.2 | 68.2 | 0.94× | 1.76× | 2.40× | 2.26× |
| name_31 | round_trip | 40.1 | 41.5 | 60.5 | 96.1 | 90.2 | 0.97× | 1.47× | 2.29× | 2.19× |
| name_80 | parse_owned | 32.3 | 34.0 | 40.7 | 59.6 | 56.0 | 0.95× | 1.18× | 1.74× | 1.65× |
| name_80 | read_all | 45.4 | 46.6 | 48.4 | 75.6 | 72.3 | 0.98× | 1.03× | 1.62× | 1.55× |
| name_80 | round_trip | 46.8 | 45.5 | 55.5 | 90.2 | 85.1 | 1.04× | 1.23× | 1.97× | 1.87× |
| blob_8 | parse_owned | 21.7 | 19.3 | 47.8 | 55.3 | 51.5 | 1.13× | 2.46× | 2.85× | 2.67× |
| blob_8 | read_all | 20.7 | 19.1 | 50.0 | 64.7 | 61.1 | 1.09× | 2.62× | 3.39× | 3.23× |
| blob_8 | round_trip | 36.2 | 34.9 | 63.8 | 84.5 | 79.6 | 1.04× | 1.83× | 2.43× | 2.28× |
| blob_4kib | parse_owned | 116.1 | 109.1 | 137.2 | 108.6 | 107.0 | 1.07× | 1.27× | 1.00× | 0.99× |
| blob_4kib | read_all | 854.4 | 846.1 | 873.3 | 855.7 | 846.4 | 1.00× | 1.03× | 1.01× | 1.00× |
| blob_4kib | round_trip | 185.3 | 174.3 | 205.6 | 198.5 | 196.2 | 1.06× | 1.18× | 1.14× | 1.13× |
| blob_1mib | parse_owned | 43,269.4 | 42,583.9 | 313,920.3 | 42,803.1 | 43,058.6 | 1.04× | 7.39× | 1.00× | 1.00× |
| blob_1mib | read_all | 225,568.3 | 231,031.6 | 500,434.3 | 224,507.5 | 232,171.5 | 0.99× | 2.19× | 0.99× | 0.98× |
| blob_1mib | round_trip | 316,923.8 | 315,949.7 | 370,353.6 | 113,094.0 | 111,892.8 | 1.01× | 1.17× | 0.36× | 0.35× |
| envelope | parse_owned | 94.5 | 94.0 | 106.1 | 125.3 | 101.9 | 1.01× | 1.13× | 1.33× | 1.09× |
| envelope | read_all | 99.4 | 99.5 | 114.2 | 165.8 | 137.8 | 1.00× | 1.15× | 1.67× | 1.38× |
| envelope | round_trip | 119.9 | 119.4 | 146.2 | 200.1 | 175.3 | 1.01× | 1.23× | 1.68× | 1.47× |
| nested_2 | parse_owned | 42.9 | 41.3 | 45.3 | 76.1 | 67.2 | 1.03× | 1.10× | 1.82× | 1.63× |
| nested_2 | read_all | 44.2 | 42.8 | 45.8 | 95.7 | 84.8 | 1.02× | 1.06× | 2.20× | 2.00× |
| nested_2 | round_trip | 67.6 | 65.0 | 66.4 | 116.4 | 107.0 | 1.04× | 1.02× | 1.80× | 1.65× |
| nested_8 | parse_owned | 85.3 | 78.8 | 219.3 | 201.8 | 192.8 | 1.08× | 2.78× | 2.55× | 2.43× |
| nested_8 | read_all | 433.1 | 310.9 | 222.1 | 261.8 | 250.5 | 1.41× | 0.72× | 0.85× | 0.81× |
| nested_8 | round_trip | 108.4 | 105.7 | 336.2 | 410.1 | 401.5 | 1.03× | 3.20× | 3.88× | 3.79× |
| nested_64 | parse_owned | 1,026.8 | 984.6 | 3,223.7 | 2,206.6 | 2,036.1 | 1.04× | 3.25× | 2.24× | 2.07× |
| nested_64 | read_all | 6,749.4 | 5,035.8 | 3,281.4 | 2,801.8 | 2,617.3 | 1.33× | 0.64× | 0.55× | 0.52× |
| nested_64 | round_trip | 1,059.2 | 1,016.9 | 19,794.1 | 4,922.9 | 4,817.2 | 1.04× | 19.39× | 4.84× | 4.74× |
| rpc_sparse | parse_owned | 16.8 | 16.7 | 47.2 | 49.7 | 44.4 | 1.01× | 2.84× | 2.97× | 2.66× |
| rpc_sparse | read_all | 28.0 | 32.8 | 51.1 | 102.2 | 94.3 | 0.88× | 1.56× | 3.14× | 2.90× |
| rpc_sparse | round_trip | 38.1 | 38.4 | 72.1 | 93.1 | 85.0 | 0.99× | 1.88× | 2.42× | 2.22× |
| rpc_sparse | build | 107.3 | 102.4 | 48.7 | 128.3 | 125.1 | 1.05× | 0.48× | 1.26× | 1.22× |
| rpc_sparse_path | parse_owned | 62.9 | 52.8 | 63.9 | 64.2 | 58.1 | 1.18× | 1.20× | 1.20× | 1.09× |
| rpc_sparse_path | read_all | 89.1 | 72.6 | 70.3 | 120.1 | 114.7 | 1.22× | 0.96× | 1.64× | 1.54× |
| rpc_sparse_path | round_trip | 102.2 | 90.3 | 90.2 | 131.8 | 124.6 | 1.12× | 1.00× | 1.46× | 1.39× |
| rpc_mixed | parse_owned | 1,101.5 | 927.0 | 1,466.6 | 980.7 | 1,007.1 | 1.15× | 1.85× | 1.05× | 1.08× |
| rpc_mixed | read_all | 876.7 | 846.0 | 1,153.4 | 831.6 | 774.8 | 1.04× | 1.37× | 0.98× | 0.92× |
| rpc_mixed | round_trip | 922.7 | 865.7 | 1,368.4 | 1,000.6 | 913.1 | 1.06× | 1.57× | 1.15× | 1.06× |
| rpc_mixed | build | 753.2 | 716.6 | 562.0 | 810.5 | 811.0 | 1.04× | 0.78× | 1.13× | 1.14× |
| tags_4 | parse_owned | 163.9 | 168.6 | 277.9 | 191.7 | 152.3 | 0.97× | 1.65× | 1.13× | 0.90× |
| tags_4 | read_all | 212.0 | 219.2 | 304.8 | 241.8 | 201.9 | 0.97× | 1.39× | 1.10× | 0.92× |
| tags_4 | round_trip | 244.1 | 258.3 | 346.8 | 323.5 | 287.7 | 0.94× | 1.35× | 1.26× | 1.11× |
| tags_4 | build | 204.2 | 216.6 | 163.1 | 249.1 | 250.2 | 0.96× | 0.76× | 1.16× | 1.16× |
| tags_64 | parse_owned | 2,037.8 | 2,115.8 | 4,849.6 | 2,299.5 | 1,714.1 | 0.97× | 2.29× | 1.09× | 0.81× |
| tags_64 | read_all | 2,881.9 | 2,938.8 | 4,954.8 | 2,835.1 | 2,317.1 | 0.98× | 1.69× | 0.96× | 0.78× |
| tags_64 | round_trip | 2,149.8 | 2,199.4 | 3,129.2 | 1,975.2 | 1,600.8 | 0.98× | 1.43× | 0.90× | 0.72× |
| tags_64 | build | 2,448.3 | 2,605.0 | 2,967.6 | 1,753.8 | 1,628.5 | 0.97× | 1.16× | 0.61× | 0.55× |
| tags_1024 | parse_owned | 24,060.6 | 23,174.5 | 48,580.4 | 22,801.7 | 15,990.0 | 1.04× | 2.10× | 0.99× | 0.69× |
| tags_1024 | read_all | 31,089.3 | 30,104.4 | 53,920.5 | 26,830.4 | 20,673.8 | 1.04× | 1.80× | 0.89× | 0.69× |
| tags_1024 | round_trip | 33,830.4 | 33,075.0 | 55,033.2 | 42,762.2 | 35,194.2 | 1.02× | 1.66× | 1.30× | 1.06× |
| tags_1024 | build | 33,147.5 | 33,820.2 | 36,034.2 | 15,322.3 | 13,904.5 | 0.98× | 1.06× | 0.45× | 0.41× |
| chunks_4 | parse_owned | 247.9 | 110.3 | 191.4 | 97.1 | 83.4 | 2.25× | 1.72× | 0.88× | 0.75× |
| chunks_4 | read_all | 294.4 | 172.3 | 242.5 | 145.3 | 133.8 | 1.71× | 1.41× | 0.85× | 0.78× |
| chunks_4 | round_trip | 275.3 | 151.5 | 225.2 | 209.1 | 185.2 | 1.81× | 1.49× | 1.38× | 1.22× |
| chunks_4 | build | 143.9 | 144.0 | 98.8 | 200.7 | 191.6 | 1.00× | 0.69× | 1.39× | 1.33× |
| chunks_64 | parse_owned | 3,067.8 | 1,079.8 | 3,021.7 | 959.0 | 591.2 | 2.83× | 2.79× | 0.89× | 0.55× |
| chunks_64 | read_all | 4,421.1 | 2,485.6 | 4,364.0 | 2,374.0 | 1,997.6 | 1.78× | 1.76× | 0.96× | 0.80× |
| chunks_64 | round_trip | 3,785.8 | 1,744.8 | 3,499.6 | 1,733.4 | 1,376.0 | 2.17× | 2.01× | 1.00× | 0.79× |
| chunks_64 | build | 3,434.8 | 3,499.2 | 2,403.9 | 2,966.0 | 3,004.6 | 0.97× | 0.69× | 0.83× | 0.85× |
| chunks_1024 | parse_owned | 72,776.9 | 31,085.3 | 111,051.6 | 58,288.1 | 51,362.1 | 2.35× | 3.56× | 1.85× | 1.63× |
| chunks_1024 | read_all | 114,890.9 | 73,385.4 | 151,116.0 | 126,475.3 | 115,924.5 | 1.56× | 2.05× | 1.70× | 1.58× |
| chunks_1024 | round_trip | 88,564.1 | 48,727.4 | 129,152.0 | 110,433.0 | 102,591.2 | 1.82× | 2.58× | 2.25× | 2.08× |
| chunks_1024 | build | 76,588.7 | 78,526.1 | 65,258.7 | 102,765.8 | 104,337.6 | 0.97× | 0.83× | 1.32× | 1.33× |
| page_4 | parse_owned | 267.8 | 276.6 | 375.8 | 424.6 | 363.8 | 0.97× | 1.35× | 1.53× | 1.33× |
| page_4 | read_all | 328.2 | 323.9 | 420.4 | 592.6 | 520.6 | 1.01× | 1.30× | 1.83× | 1.61× |
| page_4 | round_trip | 483.7 | 484.1 | 584.5 | 802.2 | 739.3 | 1.00× | 1.20× | 1.66× | 1.52× |
| page_4 | build | 333.6 | 343.9 | 271.6 | 604.0 | 637.9 | 0.97× | 0.79× | 1.75× | 1.86× |
| page_64 | parse_owned | 3,596.4 | 3,631.3 | 6,853.3 | 5,488.3 | 4,493.8 | 0.99× | 1.89× | 1.51× | 1.24× |
| page_64 | read_all | 4,358.2 | 4,317.4 | 7,497.6 | 7,422.0 | 6,373.7 | 1.01× | 1.73× | 1.72× | 1.48× |
| page_64 | round_trip | 6,354.8 | 6,413.2 | 10,117.1 | 10,290.3 | 9,223.8 | 0.99× | 1.57× | 1.60× | 1.44× |
| page_64 | build | 3,274.0 | 3,468.7 | 3,276.1 | 4,857.3 | 4,878.0 | 0.95× | 0.98× | 1.44× | 1.42× |
| page_1024 | parse_owned | 36,926.7 | 37,449.7 | 68,461.0 | 54,095.3 | 36,726.7 | 0.98× | 1.83× | 1.45× | 0.98× |
| page_1024 | read_all | 42,819.7 | 42,347.9 | 72,304.2 | 73,191.3 | 54,744.5 | 1.01× | 1.71× | 1.73× | 1.30× |
| page_1024 | round_trip | 64,709.3 | 67,336.3 | 97,737.5 | 114,680.2 | 95,204.8 | 0.96× | 1.45× | 1.70× | 1.41× |
| page_1024 | build | 73,952.9 | 74,509.1 | 89,330.4 | 102,312.9 | 104,087.7 | 0.99× | 1.18× | 1.37× | 1.38× |
| orders_8 | parse_owned | 3,469.8 | 3,437.2 | 6,368.4 | 3,213.8 | 2,636.1 | 1.01× | 1.85× | 0.94× | 0.77× |
| orders_8 | read_all | 4,765.1 | 4,506.1 | 6,804.7 | 4,229.7 | 3,633.1 | 1.06× | 1.50× | 0.94× | 0.81× |
| orders_8 | round_trip | 4,962.3 | 4,847.7 | 8,887.5 | 4,843.5 | 4,307.4 | 1.02× | 1.82× | 1.00× | 0.89× |
| orders_8 | build | 4,599.1 | 4,529.8 | 5,022.7 | 4,135.0 | 4,086.6 | 1.02× | 1.11× | 0.91× | 0.90× |
| orders_128 | parse_owned | 71,924.9 | 70,027.7 | 126,893.8 | 47,412.5 | 38,566.4 | 1.00× | 1.82× | 0.68× | 0.54× |
| orders_128 | read_all | 142,221.3 | 139,591.4 | 209,817.8 | 89,517.9 | 81,771.6 | 1.02× | 1.54× | 0.65× | 0.59× |
| orders_128 | round_trip | 142,004.9 | 139,620.8 | 236,626.5 | 117,128.8 | 108,712.6 | 1.06× | 1.70× | 0.88× | 0.80× |
| orders_128 | build | 146,683.1 | 145,021.8 | 133,762.1 | 89,315.1 | 89,200.0 | 1.01× | 0.93× | 0.62× | 0.63× |
| fixed32_8 | parse_owned | 49.9 | 50.1 | 101.8 | 98.2 | 93.9 | 0.99× | 2.05× | 1.94× | 1.89× |
| fixed32_8 | read_all | 92.5 | 61.3 | 108.7 | 109.9 | 105.2 | 1.51× | 1.76× | 1.78× | 1.71× |
| fixed32_8 | round_trip | 79.6 | 81.2 | 140.5 | 153.7 | 154.2 | 0.98× | 1.74× | 1.91× | 1.95× |
| fixed32_8 | build | 86.9 | 85.6 | 55.3 | 178.1 | 189.8 | 1.00× | 0.65× | 2.09× | 2.23× |
| fixed32_256 | parse_owned | 128.8 | 118.3 | 672.2 | 168.0 | 160.8 | 1.10× | 5.76× | 1.44× | 1.40× |
| fixed32_256 | read_all | 257.7 | 201.6 | 761.6 | 248.6 | 250.2 | 1.27× | 3.76× | 1.23× | 1.22× |
| fixed32_256 | round_trip | 173.8 | 166.2 | 1,028.7 | 430.0 | 437.5 | 1.05× | 6.28× | 2.59× | 2.65× |
| fixed32_256 | build | 113.3 | 120.3 | 359.6 | 2,409.8 | 2,450.7 | 0.94× | 3.02× | 20.08× | 20.93× |
| fixed32_1mib | parse_owned | 50,287.7 | 52,343.2 | 530,835.5 | 49,454.8 | 51,002.6 | 0.96× | 10.16× | 0.93× | 0.98× |
| fixed32_1mib | read_all | 472,291.1 | 103,683.2 | 576,448.1 | 110,006.8 | 110,734.2 | 4.60× | 5.54× | 1.08× | 1.09× |
| fixed32_1mib | round_trip | 418,315.4 | 415,464.5 | 1,156,115.8 | 857,772.0 | 857,795.5 | 1.00× | 2.76× | 2.05× | 2.04× |
| fixed32_1mib | build | 408,056.9 | 408,184.5 | 692,450.6 | 2,923,255.7 | 2,961,529.5 | 1.00× | 1.70× | 7.11× | 7.20× |
| fixed32_5mib | parse_owned | 428,695.2 | 421,037.3 | 2,538,582.5 | 423,629.3 | 422,484.2 | 1.03× | 5.98× | 1.01× | 1.01× |
| fixed32_5mib | read_all | 1,046,494.5 | 626,505.7 | 2,063,420.8 | 644,591.3 | 644,008.6 | 1.68× | 3.33× | 1.03× | 1.03× |
| fixed32_5mib | round_trip | 860,322.2 | 870,325.2 | 4,451,386.1 | 2,241,352.5 | 2,237,226.4 | 1.00× | 5.09× | 2.57× | 2.56× |
| fixed32_5mib | build | 803,851.6 | 810,750.4 | 1,681,344.5 | 6,257,831.4 | 6,279,974.6 | 1.00× | 2.09× | 7.71× | 7.84× |
| fixed64_8 | parse_owned | 73.1 | 43.2 | 56.1 | 52.4 | 50.2 | 1.70× | 1.30× | 1.22× | 1.17× |
| fixed64_8 | read_all | 103.9 | 46.9 | 58.4 | 57.7 | 56.5 | 2.18× | 1.26× | 1.23× | 1.21× |
| fixed64_8 | round_trip | 96.2 | 63.9 | 75.9 | 80.4 | 74.9 | 1.50× | 1.18× | 1.26× | 1.17× |
| fixed64_8 | build | 54.3 | 53.1 | 39.6 | 104.4 | 104.9 | 1.02× | 0.75× | 1.98× | 1.99× |
| fixed64_256 | parse_owned | 147.2 | 132.6 | 661.0 | 183.9 | 174.2 | 1.11× | 5.03× | 1.38× | 1.32× |
| fixed64_256 | read_all | 309.0 | 191.3 | 709.6 | 280.7 | 268.1 | 1.62× | 3.69× | 1.46× | 1.39× |
| fixed64_256 | round_trip | 219.5 | 211.6 | 1,055.2 | 467.8 | 460.9 | 1.04× | 5.00× | 2.19× | 2.16× |
| fixed64_256 | build | 116.5 | 147.6 | 264.0 | 1,698.8 | 2,200.8 | 1.08× | 2.36× | 15.02× | 15.05× |
| fixed64_1mib | parse_owned | 44,454.6 | 42,822.7 | 203,259.3 | 49,575.2 | 43,776.7 | 1.08× | 5.18× | 1.16× | 1.08× |
| fixed64_1mib | read_all | 389,327.8 | 71,429.8 | 254,342.0 | 69,955.1 | 75,030.9 | 6.04× | 4.07× | 1.11× | 1.14× |
| fixed64_1mib | round_trip | 315,922.7 | 316,671.6 | 593,294.4 | 655,600.1 | 660,641.2 | 1.00× | 1.87× | 2.08× | 2.08× |
| fixed64_1mib | build | 304,361.7 | 304,597.7 | 396,611.2 | 1,290,670.9 | 1,309,005.9 | 1.00× | 1.29× | 4.24× | 4.30× |
| fixed64_5mib | parse_owned | 401,476.0 | 403,861.6 | 1,041,166.7 | 401,724.5 | 401,086.4 | 1.00× | 2.58× | 1.00× | 0.99× |
| fixed64_5mib | read_all | 991,899.5 | 587,247.2 | 1,222,714.7 | 586,657.0 | 586,185.8 | 1.69× | 2.09× | 1.00× | 1.00× |
| fixed64_5mib | round_trip | 799,944.3 | 801,790.4 | 1,859,720.2 | 1,782,157.9 | 1,761,861.1 | 1.00× | 2.32× | 2.21× | 2.20× |
| fixed64_5mib | build | 806,268.1 | 807,816.3 | 1,237,199.0 | 3,980,145.6 | 3,984,116.2 | 1.00× | 1.54× | 5.00× | 4.97× |
| double_1mib | parse_owned | 45,202.1 | 45,122.5 | 297,705.2 | 47,755.3 | 48,753.0 | 0.98× | 6.69× | 1.07× | 1.11× |
| double_1mib | read_all | 339,075.3 | 61,137.5 | 320,097.5 | 86,925.1 | 62,951.3 | 5.58× | 4.91× | 1.13× | 1.05× |
| double_1mib | round_trip | 314,599.9 | 316,333.1 | 634,465.1 | 652,401.1 | 651,899.8 | 1.00× | 1.99× | 2.06× | 2.07× |
| double_1mib | build | 298,436.1 | 298,085.1 | 391,241.9 | 1,283,334.5 | 1,303,071.6 | 1.00× | 1.31× | 4.30× | 4.38× |
