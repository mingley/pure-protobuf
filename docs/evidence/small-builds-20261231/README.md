# Small message builds · December 31, 2026

[Samples](samples.csv) · [Compare script](compare.py) · [Binary hashes](binaries.sha256) · [Inputs](../native-records-20261231/)

Before is [f34f94cc](https://github.com/mingley/pure-protobuf/commit/f34f94cc). After is
the commit that adds this directory's code change, `7cc3870e`. Both binaries use
the driver of the later commit. Each number below pools two passes of nine
randomized blocks on one core with glibc malloc. A same-binary control stayed
between 0.99× and 1.01×.

## Findings

- pbrs now builds 17 of 22 inputs faster than Prost, up from 13. A build
  includes encoding and dropping the message.
- `rpc_sparse` builds 1.95× faster and reaches 1.34× Prost, up from 0.69×.
- `fixed32_8` and `fixed64_8` are level with Prost. They measured 0.96× and
  0.97× here, and 1.04× and 1.01× in a later run of 13 blocks.
- Lists of `bytes` still trail, at 0.82× to 0.95×.
- Over all 36 inputs, the geometric mean speedup is 1.01× for parses, 1.02×
  for full reads and 1.03× for round trips. A few single cases got slower.

## Causes and changes

| Cause | Change |
| --- | --- |
| `ids_mut()` allocated the grouped fields even when nothing was added | The first write creates them |
| Every list and fixed-width run had a box around its vector | The vector sits in the message |
| Short strings were written in small parts and then read back whole, which stalls | Setters build them in registers and lists build them in their slot |
| A field header took several capacity checks | One-byte tags and their length are written together |
| The first push went through the reallocation path | It allocates four slots directly |

Instructions per build, from callgrind:

| Input | Before | After | Prost |
| --- | ---: | ---: | ---: |
| rpc_sparse | 944 | 421 | 572 |
| rpc_mixed | 6,127 | 5,955 | 7,048 |
| tags_4 | 1,452 | 1,231 | 1,420 |
| page_4 | 2,287 | 2,021 | 2,373 |
| orders_8 | 39,701 | 38,015 | 60,355 |
| fixed32_8 | 787 | 545 | 513 |
| fixed64_8 | 787 | 552 | 513 |
| chunks_4 | 1,904 | 1,657 | 1,439 |
| chunks_64 | 23,836 | 22,853 | 18,681 |

## What got slower or larger

- Parsing alone is slower for `fixed64_256` (0.86×), `fixed32_256` (0.93×)
  and `tags_4` (0.95×). `fixed32_8` was about 0.80× in shorter runs and 0.99×
  in the pooled run. These parses take fewer instructions than before.
  The likely cause is a stall when the caller moves a message that was just
  written, but no hardware counter confirms it. All four still parse at least
  1.3× faster than Prost.
- A list or packed fixed-width field takes 32 bytes in its message, up from 8.
  `TestAllTypesProto3` grows from 928 to 1,768 bytes and `TestAllTypesProto2`
  from 952 to 1,240. Parsing and cloning a sparse one takes about as long as
  before.
- Debug builds of a recursive message need more stack. The 150-level merge
  test passes with 1.8 MB, up from 1.4 MB. Test threads have 2 MiB.

## Lists of bytes

`chunks_*` holds values of 16 to 255 bytes. Prost's build clones a list,
which allocates it at its final size. pbrs adds one value at a time. Against
a Prost build that also pushes, the gap is smaller:

| Input | Before | After | Prost | vs before | vs Prost |
| --- | ---: | ---: | ---: | ---: | ---: |
| chunks_4 | 130.1 | 116.1 | 106.1 | 1.12× | 0.91× |
| chunks_64 | 2,152.5 | 1,612.0 | 1,463.4 | 1.33× | 0.90× |
| chunks_1024 | 76,062.4 | 68,226.7 | 67,738.0 | 1.11× | 0.99× |

The rest comes from `ProtoBytes`. It takes 48 bytes, against 24 for `Vec<u8>`,
and drops through a call to `Bytes`. That is what lets it share a buffer with
its parent.

## Tried and rejected

- A boxed slice for `bytes` of up to 1,024 bytes. Building `chunks_64` ran at
  0.79× and encoding at 0.57× the speed of the kept version.
- A reference-counted buffer for the same values: 0.95× to 0.97× on builds and
  0.78× to 0.91× on encoding.
- Maps inside the message. Builds did not change, `TestAllTypesProto3` grew to
  2,528 bytes, and parsing a sparse one ran at 0.83×.
- The previous parse path for fixed-width runs of 128 bytes or more. The slow
  parses stayed slow and `fixed32_256` reads ran at 0.92×.

## Every build

CPU ns per message, including encoding and drop. Speedups are medians of
paired ratios.

| Input | Before | After | Prost | vs before | vs Prost |
| --- | ---: | ---: | ---: | ---: | ---: |
| rpc_sparse | 72.6 | 38.6 | 50.2 | 1.95× | 1.34× |
| rpc_mixed | 627.8 | 509.3 | 599.6 | 1.21× | 1.16× |
| tags_4 | 126.5 | 91.4 | 104.6 | 1.39× | 1.15× |
| tags_64 | 2,335.3 | 1,879.4 | 3,154.5 | 1.34× | 1.81× |
| tags_1024 | 30,132.1 | 20,211.2 | 35,327.1 | 1.49× | 1.75× |
| chunks_4 | 129.9 | 115.2 | 97.4 | 1.13× | 0.84× |
| chunks_64 | 2,142.0 | 1,631.4 | 1,330.6 | 1.31× | 0.82× |
| chunks_1024 | 49,598.7 | 42,853.9 | 40,863.8 | 1.15× | 0.95× |
| page_4 | 200.0 | 155.7 | 169.2 | 1.29× | 1.09× |
| page_64 | 3,023.5 | 2,520.2 | 3,294.5 | 1.20× | 1.29× |
| page_1024 | 62,931.3 | 53,343.2 | 72,720.2 | 1.19× | 1.33× |
| orders_8 | 6,545.0 | 5,559.6 | 8,614.9 | 1.08× | 1.49× |
| orders_128 | 128,736.7 | 119,296.5 | 132,083.8 | 1.14× | 1.17× |
| fixed32_8 | 85.4 | 59.8 | 57.4 | 1.42× | 0.96× |
| fixed32_256 | 100.5 | 73.2 | 326.2 | 1.27× | 4.26× |
| fixed32_1mib | 311,935.3 | 311,843.5 | 480,798.4 | 1.00× | 1.53× |
| fixed32_5mib | 861,980.6 | 846,720.8 | 2,247,267.1 | 1.01× | 2.59× |
| fixed64_8 | 67.8 | 49.3 | 46.9 | 1.40× | 0.97× |
| fixed64_256 | 216.6 | 156.2 | 408.5 | 1.32× | 2.78× |
| fixed64_1mib | 396,013.2 | 315,817.4 | 439,127.6 | 1.01× | 1.30× |
| fixed64_5mib | 934,384.0 | 918,185.3 | 1,490,790.1 | 1.00× | 1.58× |
| double_1mib | 376,027.0 | 391,268.3 | 537,347.2 | 1.00× | 1.35× |

## Build, encode and drop apart

Wall ns per message in batches of 32. Reading the CPU clock would cost more
than some of these steps.

| Input | Work | Before | After | Prost | vs before | vs Prost |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| rpc_sparse | build | 31.4 | 14.2 | 26.5 | 2.22× | 1.85× |
| rpc_sparse | encode | 27.6 | 18.5 | 24.4 | 1.51× | 1.34× |
| rpc_sparse | drop | 29.2 | 2.9 | 7.5 | 10.13× | 2.62× |
| rpc_mixed | build | 360.7 | 261.3 | 191.7 | 1.37× | 0.72× |
| rpc_mixed | encode | 238.7 | 214.6 | 338.7 | 1.11× | 1.56× |
| rpc_mixed | drop | 169.0 | 180.0 | 199.2 | 1.06× | 1.23× |
| tags_4 | build | 97.2 | 39.1 | 45.0 | 2.47× | 1.10× |
| tags_4 | encode | 43.1 | 42.1 | 36.5 | 1.02× | 0.87× |
| tags_4 | drop | 55.6 | 30.3 | 47.8 | 1.85× | 1.50× |
| chunks_4 | build | 150.9 | 113.0 | 71.8 | 1.35× | 0.63× |
| chunks_4 | encode | 73.4 | 67.0 | 57.1 | 1.10× | 0.87× |
| chunks_4 | drop | 125.0 | 107.8 | 67.8 | 1.17× | 0.63× |
| chunks_64 | build | 1,996.5 | 1,695.4 | 1,300.5 | 1.17× | 0.76× |
| chunks_64 | encode | 675.0 | 506.3 | 493.5 | 1.33× | 0.96× |
| chunks_64 | drop | 1,326.6 | 1,298.3 | 1,154.2 | 1.02× | 0.89× |
| page_4 | build | 142.9 | 92.3 | 69.2 | 1.49× | 0.75× |
| page_4 | encode | 133.2 | 130.2 | 147.7 | 1.04× | 1.15× |
| page_4 | drop | 65.0 | 34.9 | 73.3 | 1.72× | 1.93× |
| orders_8 | build | 3,551.3 | 3,029.4 | 4,172.0 | 1.19× | 1.42× |
| orders_8 | encode | 2,198.8 | 2,112.0 | 2,474.1 | 1.04× | 1.17× |
| orders_8 | drop | 1,027.7 | 1,187.2 | 890.3 | 1.07× | 0.90× |
| fixed32_8 | build | 24.5 | 16.2 | 9.5 | 1.51× | 0.59× |
| fixed32_8 | encode | 30.5 | 29.8 | 35.6 | 1.03× | 1.03× |
| fixed32_8 | drop | 21.0 | 13.8 | 10.4 | 1.54× | 0.77× |
| fixed64_8 | build | 23.7 | 16.7 | 8.4 | 1.41× | 0.51× |
| fixed64_8 | encode | 24.9 | 24.3 | 20.1 | 1.02× | 0.83× |
| fixed64_8 | drop | 14.3 | 9.3 | 6.9 | 1.52× | 0.75× |

`rpc_mixed` and `page_4` build slower than Prost and make it up in encoding
and drop.

## Parses, reads and round trips

`nested_2` ran at 0.84× Prost for both revisions here. A separate run of the
unchanged baseline driver against After gave 1.02× before and 1.11× Prost, so
treat its ratio to Prost as unsettled.

| Input | Work | Before | After | Prost | vs before | vs Prost |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| empty | parse_owned | 6.4 | 6.2 | 4.5 | 0.97× | 0.73× |
| empty | read_all | 7.3 | 7.2 | 6.7 | 1.03× | 0.92× |
| empty | round_trip | 16.8 | 16.6 | 7.1 | 1.01× | 0.44× |
| scalars | parse_owned | 40.5 | 38.8 | 47.1 | 1.01× | 1.23× |
| scalars | read_all | 39.4 | 38.8 | 54.9 | 1.01× | 1.25× |
| scalars | round_trip | 70.0 | 82.4 | 86.7 | 1.00× | 1.22× |
| name_3 | parse_owned | 23.2 | 22.1 | 36.8 | 1.03× | 1.68× |
| name_3 | read_all | 22.6 | 22.2 | 36.6 | 1.02× | 1.66× |
| name_3 | round_trip | 38.2 | 38.0 | 51.0 | 1.02× | 1.38× |
| name_23 | parse_owned | 28.7 | 25.8 | 48.3 | 1.03× | 1.72× |
| name_23 | read_all | 26.7 | 26.1 | 51.3 | 1.03× | 1.90× |
| name_23 | round_trip | 41.5 | 39.6 | 64.1 | 1.01× | 1.51× |
| name_31 | parse_owned | 41.1 | 40.3 | 64.5 | 1.02× | 1.59× |
| name_31 | read_all | 29.5 | 28.9 | 49.3 | 1.02× | 1.70× |
| name_31 | round_trip | 40.7 | 39.8 | 57.9 | 1.02× | 1.45× |
| name_80 | parse_owned | 34.5 | 33.4 | 38.6 | 1.03× | 1.16× |
| name_80 | read_all | 46.7 | 46.7 | 48.1 | 0.99× | 1.02× |
| name_80 | round_trip | 46.6 | 45.9 | 55.0 | 1.02× | 1.20× |
| blob_8 | parse_owned | 19.7 | 19.8 | 50.0 | 0.99× | 2.52× |
| blob_8 | read_all | 19.2 | 19.3 | 50.9 | 1.01× | 2.64× |
| blob_8 | round_trip | 34.6 | 34.9 | 67.1 | 0.99× | 1.92× |
| blob_4kib | parse_owned | 111.3 | 108.1 | 138.8 | 1.03× | 1.30× |
| blob_4kib | read_all | 850.5 | 855.4 | 878.5 | 1.00× | 1.03× |
| blob_4kib | round_trip | 176.9 | 168.6 | 206.3 | 1.05× | 1.23× |
| blob_1mib | parse_owned | 39,107.9 | 39,218.3 | 312,629.6 | 1.03× | 8.03× |
| blob_1mib | read_all | 224,882.2 | 224,656.9 | 496,192.2 | 1.00× | 2.20× |
| blob_1mib | round_trip | 315,721.5 | 316,637.9 | 373,895.2 | 1.00× | 1.18× |
| envelope | parse_owned | 113.4 | 119.5 | 113.7 | 1.04× | 1.11× |
| envelope | read_all | 143.0 | 134.1 | 158.8 | 1.06× | 1.16× |
| envelope | round_trip | 171.5 | 164.4 | 230.6 | 1.05× | 1.41× |
| nested_2 | parse_owned | 52.2 | 52.0 | 42.8 | 1.01× | 0.84× |
| nested_2 | read_all | 51.0 | 50.8 | 42.0 | 1.01× | 0.83× |
| nested_2 | round_trip | 73.5 | 72.6 | 64.1 | 1.01× | 0.87× |
| nested_8 | parse_owned | 64.3 | 64.5 | 206.5 | 0.99× | 3.21× |
| nested_8 | read_all | 188.2 | 191.1 | 210.8 | 0.98× | 1.10× |
| nested_8 | round_trip | 87.3 | 83.1 | 327.7 | 1.05× | 3.93× |
| nested_64 | parse_owned | 394.9 | 358.9 | 2,978.3 | 1.09× | 8.12× |
| nested_64 | read_all | 2,986.0 | 2,965.9 | 2,980.7 | 1.00× | 1.00× |
| nested_64 | round_trip | 411.8 | 415.9 | 20,447.6 | 0.96× | 48.28× |
| rpc_sparse | parse_owned | 17.7 | 18.4 | 49.6 | 0.97× | 2.71× |
| rpc_sparse | read_all | 30.7 | 31.1 | 51.7 | 1.00× | 1.62× |
| rpc_sparse | round_trip | 39.1 | 40.5 | 72.7 | 0.98× | 1.80× |
| rpc_sparse_path | parse_owned | 54.7 | 57.2 | 63.3 | 0.96× | 1.12× |
| rpc_sparse_path | read_all | 81.0 | 79.9 | 71.1 | 1.01× | 0.89× |
| rpc_sparse_path | round_trip | 81.5 | 85.0 | 92.3 | 0.95× | 1.08× |
| rpc_mixed | parse_owned | 633.1 | 605.4 | 1,011.6 | 1.05× | 1.68× |
| rpc_mixed | read_all | 872.0 | 1,059.7 | 1,169.9 | 1.00× | 1.30× |
| rpc_mixed | round_trip | 831.8 | 807.4 | 1,356.5 | 1.03× | 1.69× |
| tags_4 | parse_owned | 114.7 | 125.8 | 158.0 | 0.95× | 1.31× |
| tags_4 | read_all | 145.8 | 142.3 | 176.5 | 1.01× | 1.26× |
| tags_4 | round_trip | 157.4 | 154.5 | 201.5 | 0.98× | 1.31× |
| tags_64 | parse_owned | 1,549.2 | 1,378.2 | 2,441.0 | 1.12× | 1.77× |
| tags_64 | read_all | 2,117.7 | 1,949.8 | 2,917.9 | 1.10× | 1.49× |
| tags_64 | round_trip | 2,048.9 | 1,888.4 | 3,083.2 | 1.08× | 1.58× |
| tags_1024 | parse_owned | 23,251.7 | 21,424.8 | 48,139.9 | 1.11× | 2.30× |
| tags_1024 | read_all | 32,110.1 | 29,165.8 | 53,279.4 | 1.09× | 1.82× |
| tags_1024 | round_trip | 31,478.0 | 28,746.3 | 53,822.6 | 1.10× | 1.90× |
| chunks_4 | parse_owned | 113.0 | 117.6 | 182.8 | 0.96× | 1.55× |
| chunks_4 | read_all | 177.2 | 168.7 | 240.7 | 1.06× | 1.45× |
| chunks_4 | round_trip | 153.9 | 147.0 | 218.6 | 1.05× | 1.49× |
| chunks_64 | parse_owned | 1,104.2 | 1,085.7 | 2,895.8 | 1.02× | 2.66× |
| chunks_64 | read_all | 2,496.1 | 2,462.1 | 4,262.3 | 1.02× | 1.73× |
| chunks_64 | round_trip | 1,792.1 | 1,648.5 | 3,376.3 | 1.09× | 2.05× |
| chunks_1024 | parse_owned | 23,325.0 | 23,150.2 | 62,905.2 | 1.01× | 2.70× |
| chunks_1024 | read_all | 47,256.8 | 46,549.6 | 86,386.3 | 1.00× | 1.85× |
| chunks_1024 | round_trip | 36,124.6 | 33,776.4 | 74,492.9 | 1.07× | 2.21× |
| page_4 | parse_owned | 171.1 | 166.7 | 232.9 | 1.03× | 1.40× |
| page_4 | read_all | 191.2 | 179.4 | 244.4 | 1.06× | 1.36× |
| page_4 | round_trip | 272.6 | 259.5 | 343.3 | 1.05× | 1.32× |
| page_64 | parse_owned | 2,304.6 | 2,281.7 | 3,848.4 | 1.00× | 1.69× |
| page_64 | read_all | 2,661.2 | 2,587.9 | 4,078.5 | 1.02× | 1.58× |
| page_64 | round_trip | 3,740.0 | 3,650.0 | 5,558.6 | 1.02× | 1.53× |
| page_1024 | parse_owned | 37,669.4 | 37,417.0 | 58,846.4 | 1.00× | 1.58× |
| page_1024 | read_all | 43,218.0 | 42,978.3 | 62,889.1 | 1.01× | 1.46× |
| page_1024 | round_trip | 64,097.2 | 65,818.6 | 100,893.2 | 1.02× | 1.44× |
| orders_8 | parse_owned | 4,645.7 | 5,754.6 | 10,392.5 | 1.00× | 2.14× |
| orders_8 | read_all | 6,361.5 | 6,512.7 | 10,726.5 | 0.99× | 1.65× |
| orders_8 | round_trip | 6,093.0 | 5,917.9 | 12,273.9 | 1.01× | 2.10× |
| orders_128 | parse_owned | 103,634.3 | 94,949.4 | 164,765.7 | 1.06× | 1.78× |
| orders_128 | read_all | 133,464.8 | 118,598.2 | 169,961.2 | 1.07× | 1.44× |
| orders_128 | round_trip | 125,206.5 | 114,543.4 | 204,793.7 | 1.06× | 1.83× |
| fixed32_8 | parse_owned | 50.8 | 50.6 | 108.6 | 0.99× | 2.10× |
| fixed32_8 | read_all | 68.5 | 59.9 | 105.6 | 1.12× | 1.66× |
| fixed32_8 | round_trip | 69.5 | 66.9 | 111.5 | 1.06× | 1.64× |
| fixed32_256 | parse_owned | 104.6 | 111.5 | 577.6 | 0.93× | 5.02× |
| fixed32_256 | read_all | 357.3 | 364.0 | 601.2 | 1.00× | 1.67× |
| fixed32_256 | round_trip | 143.0 | 142.2 | 877.2 | 1.04× | 6.16× |
| fixed32_1mib | parse_owned | 44,426.4 | 50,783.2 | 397,001.7 | 1.00× | 9.16× |
| fixed32_1mib | read_all | 289,517.3 | 289,646.5 | 492,845.0 | 0.99× | 1.68× |
| fixed32_1mib | round_trip | 353,997.3 | 343,907.8 | 1,016,576.6 | 1.01× | 2.71× |
| fixed32_5mib | parse_owned | 424,970.6 | 409,373.9 | 1,930,497.7 | 1.01× | 4.79× |
| fixed32_5mib | read_all | 1,343,430.4 | 1,406,999.1 | 2,896,122.5 | 0.99× | 1.57× |
| fixed32_5mib | round_trip | 858,475.1 | 894,988.0 | 4,742,172.3 | 0.98× | 4.97× |
| fixed64_8 | parse_owned | 44.2 | 39.9 | 54.8 | 1.14× | 1.39× |
| fixed64_8 | read_all | 68.6 | 48.5 | 74.7 | 1.30× | 1.40× |
| fixed64_8 | round_trip | 83.6 | 65.4 | 103.3 | 1.28× | 1.56× |
| fixed64_256 | parse_owned | 133.1 | 154.8 | 615.2 | 0.86× | 4.05× |
| fixed64_256 | read_all | 347.2 | 353.7 | 613.4 | 0.96× | 1.63× |
| fixed64_256 | round_trip | 205.6 | 216.0 | 1,038.8 | 0.96× | 4.99× |
| fixed64_1mib | parse_owned | 49,410.7 | 51,697.4 | 253,914.7 | 0.99× | 4.58× |
| fixed64_1mib | read_all | 152,139.8 | 153,644.0 | 266,861.0 | 0.95× | 1.70× |
| fixed64_1mib | round_trip | 315,943.6 | 314,829.4 | 523,049.0 | 1.01× | 1.69× |
| fixed64_5mib | parse_owned | 448,130.6 | 474,793.3 | 1,154,038.8 | 0.99× | 2.71× |
| fixed64_5mib | read_all | 1,172,057.6 | 1,172,057.1 | 1,748,782.1 | 0.98× | 1.48× |
| fixed64_5mib | round_trip | 938,904.3 | 926,578.6 | 2,783,334.8 | 1.01× | 2.75× |
| double_1mib | parse_owned | 48,454.6 | 47,174.5 | 276,001.9 | 1.05× | 5.77× |
| double_1mib | read_all | 73,078.3 | 74,175.2 | 326,755.9 | 0.96× | 4.38× |
| double_1mib | round_trip | 414,125.7 | 383,104.7 | 796,410.2 | 1.00× | 1.92× |

## Repeat

```sh
bash docs/evidence/native-records-20261231/replay.sh f34f94cc 7cc3870e
python3 docs/evidence/small-builds-20261231/compare.py BEFORE AFTER \
  phase_build,phase_encode,phase_drop small 9
```

The first command builds both binaries and repeats the main comparison. The
second takes those binaries and splits the small builds. Set
`PEER=prost-push` to compare `chunks_*` with pushes.

The timings cover one Intel host with other work on neighboring cores. AMD and
Arm still need a run.
