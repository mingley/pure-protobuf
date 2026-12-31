# Packed integers in 64-byte windows · December 31, 2026

[Results](../../benchmarks/protobuf.md#packed-integers) · [Replay](replay.sh) · [Fixed samples](packed.csv) · [Shuffled samples](shuffled.csv) · [Binary hashes](binaries.sha256)

Before is [cd51c093](https://github.com/mingley/pure-protobuf/commit/cd51c093496e60a803c1a5ac35756a1ab6758c82).
pbrs is [c566e8b2](https://github.com/mingley/pure-protobuf/commit/c566e8b298d877c6e373107deee3eee844a6e1e4),
which includes the [window decoder](https://github.com/mingley/pure-protobuf/commit/9bc65dd9).
The peer is Prost 0.14.4. Both suites ran eight paired blocks on one core
of a shared Intel Xeon virtual machine (family 6, model 207) with four CPUs.

## Changes

- The decoder builds one 64-bit continuation mask per window and extracts
  each value without a branch on its width. Runs of equal width keep their
  own loops. CPUs with fast `PEXT` use it, chosen at run time, and others
  use portable shifts.
- Payloads of up to 46 bytes are stored in the field allocation. They no
  longer borrow the input or need a second allocation.
- The first read decodes outside the cache and publishes with one
  compare-exchange.

## Findings

pbrs led Prost on the median of all 72 comparisons, including all 24 full
reads. Before lost eight of those reads. The closest results are the round
trip of one `int32` (1.00×) and the read of eight shuffled wide values (1.17×).

Two cases got slower than Before:

- Reading 256 ascending `sint64` values took 359.9 ns against 329.9 and lost
  all eight blocks. It remains 2.35× faster than Prost.
- Parsing eight shuffled `uint32` values without reading them took 28.4 ns
  against 26.9 and lost six blocks. The fixed input lost seven.

Payloads of 35 to 46 bytes make one fewer allocation request and hold 64
fewer bytes after parsing. In a separate heap check of `uint32` fields with
1 to 1,025 values, live bytes after a parse, a first read and a first edit
never exceeded Before, on slices or on shared input. A short field copied
out of a shared buffer also stops keeping that buffer alive.

These timings cover the `PEXT` path on one Intel host. The portable path
passes the same decoder tests but has no timings against Prost here. AMD and
Arm hosts still need a run.

## Every case

CPU ns per message, including drop. Speedups are medians of paired ratios.

### Fixed

| Case | Work | Before | pbrs | Prost | Wins vs before | vs before | vs prost | Before vs prost |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| packed_256 | parse_owned | 66.1 | 64.2 | 807.0 | 7/8 | 1.03× | 12.56× | 12.31× |
| packed_256 | read_all | 257.6 | 258.8 | 841.2 | 3/8 | 0.99× | 3.26× | 3.31× |
| packed_256 | round_trip | 152.5 | 133.8 | 1,870.9 | 8/8 | 1.15× | 14.06× | 12.30× |
| packed_bool_1 | parse_owned | 25.3 | 24.3 | 31.7 | 8/8 | 1.05× | 1.32× | 1.25× |
| packed_bool_1 | read_all | 26.9 | 25.7 | 32.7 | 7/8 | 1.05× | 1.27× | 1.20× |
| packed_bool_1 | round_trip | 51.3 | 45.8 | 46.1 | 8/8 | 1.12× | 1.01× | 0.89× |
| packed_bool_256 | parse_owned | 58.7 | 56.5 | 691.5 | 7/8 | 1.04× | 12.20× | 11.83× |
| packed_bool_256 | read_all | 146.4 | 130.9 | 717.0 | 8/8 | 1.13× | 5.52× | 4.92× |
| packed_bool_256 | round_trip | 120.5 | 101.6 | 1,235.6 | 8/8 | 1.19× | 12.19× | 10.18× |
| packed_bool_8 | parse_owned | 25.9 | 25.5 | 47.3 | 5/8 | 1.02× | 1.87× | 1.82× |
| packed_bool_8 | read_all | 32.0 | 29.9 | 48.3 | 7/8 | 1.06× | 1.60× | 1.49× |
| packed_bool_8 | round_trip | 54.5 | 49.8 | 74.4 | 7/8 | 1.09× | 1.49× | 1.37× |
| packed_int32_1 | parse_owned | 25.6 | 24.6 | 30.2 | 7/8 | 1.04× | 1.23× | 1.18× |
| packed_int32_1 | read_all | 26.9 | 25.7 | 30.9 | 8/8 | 1.04× | 1.23× | 1.17× |
| packed_int32_1 | round_trip | 49.8 | 46.9 | 46.9 | 8/8 | 1.06× | 1.00× | 0.94× |
| packed_int32_256 | parse_owned | 105.3 | 105.8 | 1,175.7 | 6/8 | 1.02× | 11.42× | 11.08× |
| packed_int32_256 | read_all | 978.9 | 577.4 | 1,231.2 | 7/8 | 1.68× | 2.11× | 1.25× |
| packed_int32_256 | round_trip | 551.6 | 533.2 | 2,379.2 | 8/8 | 1.04× | 4.48× | 4.32× |
| packed_int32_8 | parse_owned | 27.5 | 27.7 | 88.1 | 5/8 | 1.01× | 3.24× | 3.19× |
| packed_int32_8 | read_all | 89.8 | 70.0 | 92.2 | 8/8 | 1.27× | 1.30× | 1.02× |
| packed_int32_8 | round_trip | 85.4 | 69.4 | 137.4 | 8/8 | 1.23× | 1.99× | 1.62× |
| packed_sint32_256 | parse_owned | 63.3 | 62.4 | 912.5 | 7/8 | 1.02× | 14.73× | 14.66× |
| packed_sint32_256 | read_all | 237.0 | 229.5 | 926.5 | 8/8 | 1.04× | 4.04× | 3.91× |
| packed_sint32_256 | round_trip | 171.0 | 154.7 | 1,895.4 | 8/8 | 1.10× | 12.36× | 11.18× |
| packed_sint64_256 | parse_owned | 64.6 | 62.2 | 830.0 | 7/8 | 1.05× | 13.32× | 12.74× |
| packed_sint64_256 | read_all | 329.9 | 359.9 | 844.7 | 0/8 | 0.92× | 2.35× | 2.57× |
| packed_sint64_256 | round_trip | 153.3 | 134.5 | 1,814.3 | 8/8 | 1.13× | 13.38× | 12.02× |
| packed_uint32_1 | parse_owned | 25.6 | 24.3 | 30.9 | 8/8 | 1.06× | 1.28× | 1.20× |
| packed_uint32_1 | read_all | 26.2 | 25.9 | 32.3 | 5/8 | 1.01× | 1.26× | 1.24× |
| packed_uint32_1 | round_trip | 50.1 | 47.0 | 49.2 | 8/8 | 1.07× | 1.06× | 0.98× |
| packed_uint32_256 | parse_owned | 88.4 | 86.6 | 1,190.1 | 5/8 | 1.02× | 13.70× | 13.38× |
| packed_uint32_256 | read_all | 964.7 | 524.1 | 1,233.4 | 8/8 | 1.87× | 2.34× | 1.27× |
| packed_uint32_256 | round_trip | 237.3 | 221.2 | 2,548.6 | 8/8 | 1.07× | 11.52× | 10.70× |
| packed_uint32_8 | parse_owned | 26.9 | 27.2 | 86.7 | 1/8 | 0.98× | 3.16× | 3.23× |
| packed_uint32_8 | read_all | 90.3 | 67.0 | 90.6 | 8/8 | 1.38× | 1.36× | 0.99× |
| packed_uint32_8 | round_trip | 82.2 | 63.6 | 138.3 | 8/8 | 1.29× | 2.17× | 1.69× |
| packed_uint64_256 | parse_owned | 65.9 | 63.4 | 814.5 | 7/8 | 1.03× | 12.86× | 12.40× |
| packed_uint64_256 | read_all | 242.3 | 238.4 | 831.0 | 7/8 | 1.01× | 3.48× | 3.43× |
| packed_uint64_256 | round_trip | 153.0 | 135.4 | 1,874.9 | 7/8 | 1.16× | 14.06× | 12.24× |

### Shuffled

| Case | Work | Before | pbrs | Prost | Wins vs before | vs before | vs prost | Before vs prost |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| shuffled_int32_16 | parse_owned | 56.2 | 48.9 | 195.6 | 8/8 | 1.16× | 3.98× | 3.46× |
| shuffled_int32_16 | read_all | 203.6 | 108.0 | 202.7 | 8/8 | 1.90× | 1.84× | 1.00× |
| shuffled_int32_16 | round_trip | 134.5 | 117.9 | 352.0 | 8/8 | 1.12× | 3.04× | 2.59× |
| shuffled_int32_256 | parse_owned | 111.3 | 111.9 | 3,344.6 | 3/8 | 1.00× | 30.08× | 30.10× |
| shuffled_int32_256 | read_all | 3,485.1 | 627.8 | 3,384.0 | 8/8 | 5.49× | 5.35× | 0.97× |
| shuffled_int32_256 | round_trip | 848.1 | 703.6 | 6,969.1 | 7/8 | 1.22× | 9.87× | 8.21× |
| shuffled_int32_8 | parse_owned | 27.5 | 26.8 | 93.9 | 6/8 | 1.02× | 3.48× | 3.42× |
| shuffled_int32_8 | read_all | 109.1 | 72.8 | 97.7 | 8/8 | 1.50× | 1.34× | 0.89× |
| shuffled_int32_8 | round_trip | 99.1 | 73.2 | 149.7 | 8/8 | 1.36× | 2.04× | 1.51× |
| shuffled_sint32_256 | parse_owned | 74.9 | 64.5 | 2,077.1 | 7/8 | 1.17× | 32.04× | 27.74× |
| shuffled_sint32_256 | read_all | 812.3 | 458.5 | 2,090.4 | 8/8 | 1.77× | 4.55× | 2.57× |
| shuffled_sint32_256 | round_trip | 188.6 | 158.3 | 4,298.5 | 8/8 | 1.19× | 27.21× | 22.76× |
| shuffled_sint64_256 | parse_owned | 73.6 | 65.4 | 2,001.1 | 8/8 | 1.12× | 30.56× | 26.98× |
| shuffled_sint64_256 | read_all | 816.1 | 487.8 | 2,020.1 | 8/8 | 1.67× | 4.14× | 2.49× |
| shuffled_sint64_256 | round_trip | 170.6 | 137.1 | 4,270.1 | 7/8 | 1.24× | 31.13× | 24.98× |
| shuffled_uint32_16 | parse_owned | 54.6 | 26.7 | 191.8 | 8/8 | 1.99× | 7.12× | 3.55× |
| shuffled_uint32_16 | read_all | 195.8 | 79.0 | 200.3 | 8/8 | 2.46× | 2.53× | 1.02× |
| shuffled_uint32_16 | round_trip | 117.7 | 70.9 | 310.4 | 8/8 | 1.66× | 4.36× | 2.63× |
| shuffled_uint32_256 | parse_owned | 102.4 | 81.0 | 2,827.5 | 8/8 | 1.26× | 35.18× | 27.64× |
| shuffled_uint32_256 | read_all | 3,181.9 | 557.2 | 2,868.1 | 8/8 | 5.74× | 5.15× | 0.90× |
| shuffled_uint32_256 | round_trip | 259.7 | 214.8 | 6,168.4 | 8/8 | 1.21× | 28.44× | 23.43× |
| shuffled_uint32_8 | parse_owned | 26.9 | 28.4 | 89.4 | 2/8 | 0.94× | 3.12× | 3.29× |
| shuffled_uint32_8 | read_all | 110.3 | 68.0 | 90.9 | 8/8 | 1.61× | 1.35× | 0.83× |
| shuffled_uint32_8 | round_trip | 84.8 | 67.1 | 152.0 | 8/8 | 1.26× | 2.27× | 1.79× |
| shuffled_uint64_256 | parse_owned | 75.6 | 63.6 | 2,027.2 | 8/8 | 1.20× | 32.01× | 26.90× |
| shuffled_uint64_256 | read_all | 838.2 | 400.2 | 2,062.0 | 8/8 | 2.11× | 5.17× | 2.46× |
| shuffled_uint64_256 | round_trip | 171.6 | 136.8 | 4,243.3 | 8/8 | 1.25× | 31.08× | 24.59× |
| shuffled_wide_256 | parse_owned | 138.7 | 124.2 | 3,330.7 | 7/8 | 1.10× | 26.79× | 24.04× |
| shuffled_wide_256 | read_all | 3,970.8 | 1,046.3 | 3,340.1 | 8/8 | 3.81× | 3.21× | 0.84× |
| shuffled_wide_256 | round_trip | 351.1 | 292.0 | 7,356.5 | 8/8 | 1.21× | 25.11× | 20.85× |
| shuffled_wide_8 | parse_owned | 53.7 | 26.2 | 93.1 | 8/8 | 2.03× | 3.51× | 1.72× |
| shuffled_wide_8 | read_all | 138.7 | 80.7 | 94.4 | 8/8 | 1.72× | 1.17× | 0.68× |
| shuffled_wide_8 | round_trip | 116.3 | 60.6 | 155.4 | 8/8 | 1.90× | 2.55× | 1.36× |
