# Eight uploads with a fixed Tonic server

Sixteen blocks per codec. The cgroup reported throttling during 0 of 256 runs. No samples were removed. [Method](README.md) · [All runs](samples.csv)

## prost

Median rates and process CPU per measured call. Client switch counts are voluntary, per call. Latencies are in µs. Tonic uses Prost throughout. Repeat is the same native binary.

| Client | Workers | RPC/s | Client µs | Server µs | Switches | p50 | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| before | 1 | 47,091 | 15.18 | 29.14 | 0.187 | 159.2 | 371.4 |
| before | 2 | 37,885 | 35.25 | 28.00 | 1.182 | 202.7 | 437.8 |
| native | 1 | 45,665 | 15.11 | 30.14 | 0.194 | 162.5 | 369.4 |
| native | 2 | 37,259 | 35.02 | 27.01 | 1.152 | 203.0 | 442.9 |
| repeat | 1 | 44,603 | 15.41 | 31.20 | 0.202 | 170.6 | 379.7 |
| repeat | 2 | 35,794 | 35.17 | 28.99 | 1.179 | 206.2 | 442.8 |
| tonic | 1 | 35,933 | 25.02 | 36.32 | 0.085 | 209.1 | 440.8 |
| tonic | 2 | 28,079 | 51.80 | 36.16 | 1.031 | 268.0 | 584.9 |

Paired medians and wins. Rates use the first client divided by the second. Costs use the reverse, so above one always favors the first.

| Comparison | RPC/s | Client CPU | Server CPU | Call p99 |
| --- | ---: | ---: | ---: | ---: |
| native vs before, 1 worker | 0.996× (7/16) | 1.021× (11/16) | 0.963× (7/16) | 0.979× (7/16) |
| repeat vs before, 1 worker | 0.987× (7/16) | 1.014× (8/16) | 1.014× (9/16) | 0.976× (8/16) |
| native vs repeat, 1 worker | 0.992× (8/16) | 0.995× (7/16) | 0.995× (8/16) | 1.035× (10/16) |
| native vs tonic, 1 worker | 1.322× (16/16) | 1.690× (16/16) | 1.223× (13/16) | 1.162× (16/16) |
| before vs tonic, 1 worker | 1.304× (16/16) | 1.642× (16/16) | 1.155× (16/16) | 1.194× (15/16) |
| native vs before, 2 workers | 0.998× (8/16) | 0.985× (6/16) | 1.015× (9/16) | 1.017× (8/16) |
| repeat vs before, 2 workers | 0.986× (8/16) | 1.007× (9/16) | 1.013× (8/16) | 0.979× (5/16) |
| native vs repeat, 2 workers | 1.013× (9/16) | 0.971× (7/16) | 1.040× (11/16) | 1.057× (10/16) |
| native vs tonic, 2 workers | 1.371× (15/16) | 1.485× (16/16) | 1.447× (14/16) | 1.350× (15/16) |
| before vs tonic, 2 workers | 1.389× (16/16) | 1.467× (16/16) | 1.400× (15/16) | 1.328× (16/16) |
| native, one vs two | 1.226× (14/16) | 2.326× (16/16) | 0.916× (4/16) | 1.156× (15/16) |
| repeat, one vs two | 1.249× (14/16) | 2.333× (16/16) | 0.970× (6/16) | 1.201× (14/16) |
| before, one vs two | 1.237× (15/16) | 2.294× (16/16) | 0.974× (6/16) | 1.184× (14/16) |
| tonic, one vs two | 1.257× (16/16) | 2.072× (16/16) | 1.052× (8/16) | 1.315× (15/16) |

Median absolute rate difference (native divided by repeat, relative to one) was 9.0% with one worker and 17.1% with two.

One worker divided by two, paired RPC rates by placement. Eight blocks each.

| Client CPUs | Before | Native | Repeat | Tonic |
| --- | ---: | ---: | ---: | ---: |
| 2,3 | 1.273× | 1.238× | 1.158× | 1.301× |
| 0,1 | 1.217× | 1.193× | 1.261× | 1.242× |

## pbrs

Median rates and process CPU per measured call. Client switch counts are voluntary, per call. Latencies are in µs. Tonic uses Prost throughout. Repeat is the same native binary.

| Client | Workers | RPC/s | Client µs | Server µs | Switches | p50 | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| before | 1 | 48,043 | 14.80 | 28.46 | 0.191 | 154.7 | 374.7 |
| before | 2 | 37,938 | 32.27 | 29.45 | 1.133 | 199.2 | 445.8 |
| native | 1 | 43,749 | 14.88 | 31.43 | 0.211 | 171.6 | 380.9 |
| native | 2 | 36,763 | 34.26 | 28.53 | 1.144 | 200.1 | 457.1 |
| repeat | 1 | 44,635 | 14.65 | 31.13 | 0.210 | 171.9 | 370.6 |
| repeat | 2 | 42,706 | 28.92 | 26.47 | 1.071 | 177.8 | 423.1 |
| tonic | 1 | 34,374 | 25.94 | 36.54 | 0.070 | 213.5 | 498.3 |
| tonic | 2 | 28,292 | 50.58 | 37.84 | 1.025 | 263.0 | 639.7 |

Paired medians and wins. Rates use the first client divided by the second. Costs use the reverse, so above one always favors the first.

| Comparison | RPC/s | Client CPU | Server CPU | Call p99 |
| --- | ---: | ---: | ---: | ---: |
| native vs before, 1 worker | 0.993× (7/16) | 0.993× (8/16) | 0.969× (7/16) | 1.041× (10/16) |
| repeat vs before, 1 worker | 1.008× (9/16) | 1.050× (10/16) | 1.010× (9/16) | 1.036× (10/16) |
| native vs repeat, 1 worker | 0.985× (5/16) | 0.979× (6/16) | 0.977× (6/16) | 0.945× (6/16) |
| native vs tonic, 1 worker | 1.269× (16/16) | 1.665× (16/16) | 1.234× (15/16) | 1.216× (16/16) |
| before vs tonic, 1 worker | 1.403× (15/16) | 1.702× (16/16) | 1.335× (15/16) | 1.260× (15/16) |
| native vs before, 2 workers | 1.015× (9/16) | 1.011× (8/16) | 0.975× (7/16) | 0.935× (5/16) |
| repeat vs before, 2 workers | 1.104× (11/16) | 1.195× (12/16) | 1.031× (10/16) | 1.086× (11/16) |
| native vs repeat, 2 workers | 0.906× (5/16) | 0.840× (4/16) | 0.903× (4/16) | 0.863× (5/16) |
| native vs tonic, 2 workers | 1.338× (16/16) | 1.572× (16/16) | 1.333× (16/16) | 1.277× (15/16) |
| before vs tonic, 2 workers | 1.341× (16/16) | 1.618× (16/16) | 1.269× (15/16) | 1.345× (15/16) |
| native, one vs two | 1.210× (15/16) | 2.293× (16/16) | 0.981× (7/16) | 1.200× (14/16) |
| repeat, one vs two | 1.205× (11/16) | 1.992× (16/16) | 0.917× (7/16) | 1.189× (12/16) |
| before, one vs two | 1.307× (15/16) | 2.286× (16/16) | 1.142× (10/16) | 1.183× (14/16) |
| tonic, one vs two | 1.275× (16/16) | 2.112× (16/16) | 1.029× (10/16) | 1.260× (16/16) |

Median absolute rate difference (native divided by repeat, relative to one) was 5.7% with one worker and 11.1% with two.

One worker divided by two, paired RPC rates by placement. Eight blocks each.

| Client CPUs | Before | Native | Repeat | Tonic |
| --- | ---: | ---: | ---: | ---: |
| 2,3 | 1.304× | 1.153× | 0.962× | 1.227× |
| 0,1 | 1.307× | 1.235× | 1.260× | 1.294× |
