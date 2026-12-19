# Streaming against a fixed Tonic server

All runs, including failures. Latencies are ms. CPU is µs per successful call. Counts are sums. Rates, CPU and quantiles are medians of six runs. Peak lag is the worst lag in any run. We report latency only when all six runs passed. Scheduled runs must complete every call and keep maximum lag at or below 10% of median completion time.

| Load | Client | Complete | Valid | Success | Rejected | Failed | Missing | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 | Lag p50 | Lag p99 | Peak lag |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 6/6 | 6/6 | 130,795 | 0 | 0 | 0 | 10,858 | 22.50 | 0.453 | 1.693 | 11.692 | 13.791 | – | – | – |
| below | indexed | 6/6 | 6/6 | 130,833 | 0 | 0 | 0 | 10,864 | 22.99 | 0.441 | 1.785 | 11.684 | 13.707 | – | – | – |
| below | tonic | 6/6 | 6/6 | 129,176 | 0 | 0 | 0 | 10,742 | 30.47 | 0.540 | 3.091 | 11.757 | 14.701 | – | – | – |
| double | before | 6/6 | 6/6 | 252,387 | 0 | 0 | 0 | 20,860 | 32.20 | 9.476 | 62.951 | 20.796 | 74.388 | – | – | – |
| double | indexed | 6/6 | 6/6 | 257,447 | 0 | 0 | 0 | 21,301 | 25.38 | 8.262 | 64.544 | 19.606 | 75.744 | – | – | – |
| double | tonic | 6/6 | 6/6 | 244,821 | 0 | 0 | 0 | 20,034 | 26.45 | 13.612 | 23.219 | 24.907 | 36.908 | – | – | – |
| quad | before | 6/6 | 6/6 | 235,068 | 0 | 0 | 0 | 19,180 | 63.23 | 29.324 | 187.024 | 40.508 | 198.338 | – | – | – |
| quad | indexed | 6/6 | 6/6 | 255,233 | 0 | 0 | 0 | 20,768 | 40.13 | 25.777 | 175.446 | 36.928 | 187.056 | – | – | – |
| quad | tonic | 6/6 | 6/6 | 232,724 | 0 | 0 | 0 | 19,751 | 35.91 | 39.643 | 57.216 | 50.999 | 69.355 | – | – | – |
| no-gap | before | 6/6 | 6/6 | 719,560 | 0 | 0 | 0 | 61,176 | 20.59 | 6.935 | 26.357 | 7.054 | 26.529 | – | – | – |
| no-gap | indexed | 6/6 | 6/6 | 726,999 | 0 | 0 | 0 | 53,887 | 23.74 | 8.116 | 30.382 | 8.216 | 30.623 | – | – | – |
| no-gap | tonic | 6/6 | 6/6 | 641,007 | 0 | 0 | 0 | 56,097 | 26.68 | 9.179 | 17.657 | 9.263 | 17.827 | – | – | – |
| light | before | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,463 | 34.39 | – | – | – | – | 0.696 | 2.419 | 40.611 |
| light | indexed | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,461 | 33.30 | – | – | – | – | 0.681 | 1.365 | 8.753 |
| light | tonic | 5/6 | 0/6 | 77,845 | 161 | 0 | 0 | 6,460 | 45.57 | – | – | – | – | 0.683 | 1.617 | 34.846 |
| scheduled | before | 2/6 | 0/6 | 201,787 | 2,213 | 0 | 0 | 16,764 | 27.54 | – | – | – | – | 0.737 | 6.377 | 28.251 |
| scheduled | indexed | 3/6 | 0/6 | 202,873 | 1,127 | 0 | 0 | 16,876 | 27.31 | – | – | – | – | 0.711 | 2.345 | 12.722 |
| scheduled | tonic | 2/6 | 0/6 | 198,980 | 5,020 | 0 | 0 | 16,732 | 38.61 | – | – | – | – | 0.726 | 8.521 | 54.336 |
| overload | before | 0/6 | 0/6 | 250,656 | 49,344 | 0 | 0 | 20,546 | 41.49 | – | – | – | – | 0.692 | 3.376 | 41.045 |
| overload | indexed | 0/6 | 0/6 | 253,604 | 46,396 | 0 | 0 | 21,059 | 26.87 | – | – | – | – | 0.628 | 1.826 | 30.085 |
| overload | tonic | 0/6 | 0/6 | 240,219 | 59,781 | 0 | 0 | 20,038 | 34.09 | – | – | – | – | 0.649 | 2.381 | 72.573 |

## Valid pairs

Median paired ratios and wins. Above one favors indexed. Calls/s uses indexed divided by peer. Costs use peer divided by indexed. Each cell counts wins over the matched peer.

| Load | Peer | Pairs | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 6/6 | 1.000× (3) | 1.007× (3) | 1.038× (3) | 0.917× (2) | 1.000× (3) | 1.002× (3) |
| below | tonic | 6/6 | 1.011× (5) | 1.299× (6) | 1.232× (5) | 1.803× (6) | 1.005× (4) | 1.049× (4) |
| double | before | 6/6 | 1.022× (5) | 1.283× (6) | 1.151× (5) | 0.976× (1) | 1.066× (5) | 0.979× (2) |
| double | tonic | 6/6 | 1.051× (6) | 1.012× (3) | 1.618× (6) | 0.334× (0) | 1.256× (6) | 0.455× (0) |
| quad | before | 6/6 | 1.091× (6) | 1.630× (5) | 1.140× (6) | 1.082× (5) | 1.094× (6) | 1.076× (5) |
| quad | tonic | 6/6 | 1.060× (6) | 0.915× (3) | 1.546× (6) | 0.320× (1) | 1.377× (6) | 0.365× (1) |
| no-gap | before | 6/6 | 1.079× (4) | 1.110× (4) | 1.022× (3) | 0.965× (3) | 1.022× (3) | 0.965× (3) |
| no-gap | tonic | 6/6 | 1.191× (4) | 1.233× (4) | 1.390× (5) | 0.606× (0) | 1.388× (5) | 0.610× (0) |
| light | before | 0/6 | – | – | – | – | – | – |
| light | tonic | 0/6 | – | – | – | – | – | – |
| scheduled | before | 0/6 | – | – | – | – | – | – |
| scheduled | tonic | 0/6 | – | – | – | – | – | – |
| overload | before | 0/6 | – | – | – | – | – | – |
| overload | tonic | 0/6 | – | – | – | – | – | – |
