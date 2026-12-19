# Streaming against a fixed Tonic server

All runs, including failures. Latencies are ms. CPU is µs per successful call. Counts are sums. Rates, CPU and quantiles are medians of six runs. Peak lag is the worst lag in any run. We report latency only when all six runs passed. Scheduled runs must complete every call and keep maximum lag at or below 10% of median completion time.

| Load | Client | Complete | Valid | Success | Rejected | Failed | Missing | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 | Lag p50 | Lag p99 | Peak lag |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 6/6 | 6/6 | 131,032 | 0 | 0 | 0 | 10,806 | 19.86 | 0.417 | 1.349 | 11.758 | 13.310 | – | – | – |
| below | candidate | 6/6 | 6/6 | 131,411 | 0 | 0 | 0 | 10,885 | 19.75 | 0.422 | 1.629 | 11.669 | 13.460 | – | – | – |
| below | tonic | 6/6 | 6/6 | 128,387 | 0 | 0 | 0 | 10,655 | 27.79 | 0.493 | 4.266 | 11.749 | 17.395 | – | – | – |
| double | before | 6/6 | 6/6 | 248,898 | 0 | 0 | 0 | 20,711 | 31.69 | 9.154 | 67.292 | 20.436 | 78.651 | – | – | – |
| double | candidate | 6/6 | 6/6 | 247,857 | 0 | 0 | 0 | 20,526 | 36.07 | 9.193 | 67.318 | 20.428 | 78.710 | – | – | – |
| double | tonic | 6/6 | 6/6 | 233,964 | 0 | 0 | 0 | 19,293 | 29.05 | 13.414 | 40.605 | 24.656 | 53.384 | – | – | – |
| quad | before | 6/6 | 6/6 | 254,293 | 0 | 0 | 0 | 20,817 | 45.17 | 25.969 | 173.580 | 37.197 | 184.682 | – | – | – |
| quad | candidate | 6/6 | 6/6 | 255,985 | 0 | 0 | 0 | 21,004 | 39.40 | 25.269 | 170.414 | 36.618 | 181.804 | – | – | – |
| quad | tonic | 6/6 | 6/6 | 230,448 | 0 | 0 | 0 | 18,770 | 43.03 | 40.196 | 70.711 | 51.642 | 82.096 | – | – | – |
| no-gap | before | 6/6 | 6/6 | 757,286 | 0 | 0 | 0 | 62,282 | 20.92 | 6.956 | 26.459 | 7.042 | 26.609 | – | – | – |
| no-gap | candidate | 6/6 | 6/6 | 757,736 | 0 | 0 | 0 | 58,450 | 22.61 | 7.234 | 31.047 | 7.353 | 31.291 | – | – | – |
| no-gap | tonic | 6/6 | 6/6 | 680,600 | 0 | 0 | 0 | 61,580 | 22.67 | 7.089 | 19.686 | 7.175 | 19.953 | – | – | – |
| light | before | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,461 | 34.82 | – | – | – | – | 0.686 | 2.059 | 26.491 |
| light | candidate | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,462 | 34.50 | – | – | – | – | 0.691 | 1.526 | 60.367 |
| light | tonic | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,461 | 46.72 | – | – | – | – | 0.695 | 3.048 | 39.274 |
| scheduled | before | 4/6 | 0/6 | 202,830 | 1,170 | 0 | 0 | 16,854 | 24.51 | – | – | – | – | 0.700 | 2.241 | 40.816 |
| scheduled | candidate | 4/6 | 0/6 | 203,381 | 619 | 0 | 0 | 16,826 | 28.34 | – | – | – | – | 0.712 | 1.882 | 26.941 |
| scheduled | tonic | 3/6 | 0/6 | 200,164 | 3,836 | 0 | 0 | 16,613 | 43.18 | – | – | – | – | 0.719 | 4.035 | 55.492 |
| overload | before | 0/6 | 0/6 | 248,393 | 51,607 | 0 | 0 | 20,206 | 30.92 | – | – | – | – | 0.657 | 7.832 | 30.167 |
| overload | candidate | 0/6 | 0/6 | 252,627 | 47,373 | 0 | 0 | 21,064 | 26.46 | – | – | – | – | 0.636 | 1.881 | 33.107 |
| overload | tonic | 0/6 | 0/6 | 239,439 | 60,561 | 0 | 0 | 19,913 | 34.41 | – | – | – | – | 0.637 | 3.951 | 64.930 |

## Valid pairs

Median paired ratios and wins. Above one favors candidate. Calls/s uses candidate divided by peer. Costs use peer divided by candidate. Each cell counts wins over the matched peer.

| Load | Peer | Pairs | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 6/6 | 1.006× (3) | 1.021× (4) | 0.989× (2) | 1.012× (3) | 1.007× (6) | 1.004× (3) |
| below | tonic | 6/6 | 1.023× (6) | 1.444× (6) | 1.207× (6) | 2.663× (6) | 1.007× (5) | 1.284× (6) |
| double | before | 6/6 | 1.014× (4) | 0.917× (2) | 1.005× (3) | 1.019× (3) | 1.000× (3) | 1.031× (3) |
| double | tonic | 6/6 | 1.068× (4) | 0.925× (2) | 1.473× (6) | 0.612× (1) | 1.205× (6) | 0.685× (2) |
| quad | before | 6/6 | 1.012× (3) | 1.202× (4) | 1.020× (3) | 1.026× (4) | 1.010× (3) | 1.024× (4) |
| quad | tonic | 6/6 | 1.114× (6) | 1.014× (3) | 1.584× (6) | 0.413× (0) | 1.402× (6) | 0.451× (0) |
| no-gap | before | 6/6 | 1.013× (3) | 0.940× (3) | 0.994× (3) | 0.899× (2) | 1.002× (3) | 0.904× (2) |
| no-gap | tonic | 6/6 | 1.108× (4) | 1.136× (4) | 1.139× (4) | 0.925× (1) | 1.138× (4) | 0.925× (1) |
| light | before | 0/6 | – | – | – | – | – | – |
| light | tonic | 0/6 | – | – | – | – | – | – |
| scheduled | before | 0/6 | – | – | – | – | – | – |
| scheduled | tonic | 0/6 | – | – | – | – | – | – |
| overload | before | 0/6 | – | – | – | – | – | – |
| overload | tonic | 0/6 | – | – | – | – | – | – |
