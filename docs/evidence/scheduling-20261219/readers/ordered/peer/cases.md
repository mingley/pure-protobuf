# Streaming against a fixed Tonic server

All runs, including failures. Latencies are ms. CPU is µs per successful call. Counts are sums. Rates, CPU and quantiles are medians of six runs. Peak lag is the worst lag in any run. We report latency only when all six runs passed. Scheduled runs must complete every call and keep maximum lag at or below 10% of median completion time.

| Load | Client | Complete | Valid | Success | Rejected | Failed | Missing | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 | Lag p50 | Lag p99 | Peak lag |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 6/6 | 6/6 | 130,366 | 0 | 0 | 0 | 10,763 | 19.59 | 0.433 | 2.897 | 11.692 | 16.002 | – | – | – |
| below | ordered | 6/6 | 6/6 | 130,558 | 0 | 0 | 0 | 10,865 | 20.14 | 0.438 | 1.860 | 11.683 | 13.319 | – | – | – |
| below | tonic | 6/6 | 6/6 | 130,551 | 0 | 0 | 0 | 10,833 | 27.09 | 0.520 | 2.244 | 11.674 | 13.981 | – | – | – |
| double | before | 6/6 | 6/6 | 255,088 | 0 | 0 | 0 | 21,127 | 27.60 | 8.906 | 65.341 | 20.135 | 76.534 | – | – | – |
| double | ordered | 6/6 | 6/6 | 247,187 | 0 | 0 | 0 | 20,405 | 24.35 | 12.615 | 54.841 | 23.713 | 66.210 | – | – | – |
| double | tonic | 6/6 | 6/6 | 243,557 | 0 | 0 | 0 | 20,085 | 33.09 | 13.652 | 20.110 | 24.854 | 32.084 | – | – | – |
| quad | before | 6/6 | 6/6 | 257,292 | 0 | 0 | 0 | 20,891 | 36.39 | 24.652 | 181.035 | 35.931 | 192.350 | – | – | – |
| quad | ordered | 6/6 | 6/6 | 247,844 | 0 | 0 | 0 | 20,316 | 26.03 | 21.949 | 201.137 | 33.688 | 212.500 | – | – | – |
| quad | tonic | 6/6 | 6/6 | 247,229 | 0 | 0 | 0 | 20,120 | 31.18 | 38.788 | 47.981 | 50.038 | 59.047 | – | – | – |
| no-gap | before | 6/6 | 6/6 | 663,756 | 0 | 0 | 0 | 56,361 | 24.38 | 7.981 | 26.964 | 8.034 | 27.338 | – | – | – |
| no-gap | ordered | 6/6 | 6/6 | 785,553 | 0 | 0 | 0 | 61,562 | 21.71 | 7.387 | 20.720 | 7.494 | 21.284 | – | – | – |
| no-gap | tonic | 6/6 | 6/6 | 603,484 | 0 | 0 | 0 | 49,949 | 30.37 | 10.319 | 23.220 | 10.414 | 23.285 | – | – | – |
| light | before | 5/6 | 0/6 | 78,005 | 1 | 0 | 0 | 6,461 | 35.51 | – | – | – | – | 0.695 | 1.613 | 21.482 |
| light | ordered | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,461 | 33.41 | – | – | – | – | 0.689 | 1.407 | 44.100 |
| light | tonic | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,461 | 45.60 | – | – | – | – | 0.695 | 3.245 | 24.178 |
| scheduled | before | 3/6 | 0/6 | 203,437 | 563 | 0 | 0 | 16,843 | 24.40 | – | – | – | – | 0.723 | 1.839 | 11.742 |
| scheduled | ordered | 6/6 | 0/6 | 204,000 | 0 | 0 | 0 | 16,862 | 25.15 | – | – | – | – | 0.702 | 1.706 | 13.401 |
| scheduled | tonic | 5/6 | 0/6 | 203,732 | 268 | 0 | 0 | 16,830 | 35.27 | – | – | – | – | 0.721 | 1.845 | 29.205 |
| overload | before | 0/6 | 0/6 | 252,557 | 47,443 | 0 | 0 | 21,016 | 24.06 | – | – | – | – | 0.658 | 2.241 | 19.957 |
| overload | ordered | 0/6 | 0/6 | 248,979 | 51,021 | 0 | 0 | 20,755 | 22.61 | – | – | – | – | 0.616 | 2.179 | 33.812 |
| overload | tonic | 0/6 | 0/6 | 243,011 | 56,989 | 0 | 0 | 20,019 | 32.32 | – | – | – | – | 0.629 | 2.176 | 20.603 |

## Valid pairs

Median paired ratios and wins. Above one favors ordered. Calls/s uses ordered divided by peer. Costs use peer divided by ordered. Each cell counts wins over the matched peer.

| Load | Peer | Pairs | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 6/6 | 1.001× (3) | 0.982× (2) | 0.958× (2) | 1.195× (4) | 0.998× (3) | 1.102× (3) |
| below | tonic | 6/6 | 1.004× (4) | 1.368× (6) | 1.143× (6) | 1.312× (5) | 0.994× (2) | 1.027× (5) |
| double | before | 6/6 | 0.974× (0) | 1.004× (3) | 0.707× (0) | 1.235× (6) | 0.848× (0) | 1.194× (6) |
| double | tonic | 6/6 | 1.018× (5) | 0.975× (2) | 1.096× (6) | 0.380× (0) | 1.060× (6) | 0.500× (0) |
| quad | before | 6/6 | 0.987× (1) | 1.464× (5) | 1.137× (5) | 0.897× (0) | 1.079× (5) | 0.903× (0) |
| quad | tonic | 6/6 | 0.997× (3) | 1.076× (5) | 1.737× (6) | 0.227× (0) | 1.486× (6) | 0.267× (0) |
| no-gap | before | 6/6 | 1.139× (4) | 1.184× (3) | 1.083× (3) | 1.328× (5) | 1.086× (3) | 1.301× (5) |
| no-gap | tonic | 6/6 | 1.357× (6) | 1.482× (6) | 1.403× (5) | 1.084× (4) | 1.401× (5) | 1.081× (4) |
| light | before | 0/6 | – | – | – | – | – | – |
| light | tonic | 0/6 | – | – | – | – | – | – |
| scheduled | before | 0/6 | – | – | – | – | – | – |
| scheduled | tonic | 0/6 | – | – | – | – | – | – |
| overload | before | 0/6 | – | – | – | – | – | – |
| overload | tonic | 0/6 | – | – | – | – | – | – |
