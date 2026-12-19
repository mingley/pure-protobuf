# Streaming against a fixed Tonic server

All runs, including failures. Latencies are ms. CPU is µs per successful call. Counts are sums. Rates, CPU and quantiles are medians of six runs. Peak lag is the worst lag in any run. We report latency only when all six runs passed. Scheduled runs must complete every call and keep maximum lag at or below 10% of median completion time.

| Load | Client | Complete | Valid | Success | Rejected | Failed | Missing | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 | Lag p50 | Lag p99 | Peak lag |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 6/6 | 6/6 | 130,012 | 0 | 0 | 0 | 10,758 | 22.91 | 0.439 | 2.242 | 11.711 | 14.541 | – | – | – |
| below | candidate | 6/6 | 6/6 | 129,528 | 0 | 0 | 0 | 10,785 | 25.12 | 0.486 | 1.981 | 11.769 | 13.599 | – | – | – |
| below | tonic | 6/6 | 6/6 | 125,798 | 0 | 0 | 0 | 10,585 | 35.92 | 0.610 | 5.290 | 11.812 | 20.668 | – | – | – |
| double | before | 6/6 | 6/6 | 255,837 | 0 | 0 | 0 | 21,177 | 23.55 | 8.357 | 66.893 | 19.677 | 78.254 | – | – | – |
| double | candidate | 6/6 | 6/6 | 254,718 | 0 | 0 | 0 | 20,926 | 23.73 | 8.432 | 68.042 | 19.787 | 79.869 | – | – | – |
| double | tonic | 6/6 | 6/6 | 243,161 | 0 | 0 | 0 | 20,068 | 24.91 | 13.556 | 24.384 | 24.830 | 47.061 | – | – | – |
| quad | before | 6/6 | 6/6 | 256,664 | 0 | 0 | 0 | 20,796 | 35.74 | 24.977 | 175.023 | 36.498 | 187.380 | – | – | – |
| quad | candidate | 6/6 | 6/6 | 255,373 | 0 | 0 | 0 | 20,974 | 36.63 | 25.117 | 172.687 | 36.508 | 184.192 | – | – | – |
| quad | tonic | 6/6 | 6/6 | 239,122 | 0 | 0 | 0 | 19,785 | 32.15 | 39.099 | 63.081 | 50.385 | 79.601 | – | – | – |
| no-gap | before | 6/6 | 6/6 | 779,027 | 0 | 0 | 0 | 66,165 | 20.28 | 6.617 | 24.972 | 6.683 | 25.157 | – | – | – |
| no-gap | candidate | 6/6 | 6/6 | 747,178 | 0 | 0 | 0 | 62,628 | 21.40 | 7.108 | 25.467 | 7.187 | 25.660 | – | – | – |
| no-gap | tonic | 6/6 | 6/6 | 691,401 | 0 | 0 | 0 | 54,876 | 25.89 | 7.451 | 26.466 | 7.550 | 26.484 | – | – | – |
| light | before | 5/6 | 0/6 | 77,986 | 0 | 20 | 0 | 6,459 | 33.65 | – | – | – | – | 0.683 | 1.565 | 58.033 |
| light | candidate | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,463 | 37.07 | – | – | – | – | 0.694 | 2.327 | 33.450 |
| light | tonic | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,461 | 44.27 | – | – | – | – | 0.699 | 4.350 | 30.701 |
| scheduled | before | 1/6 | 0/6 | 201,618 | 2,382 | 0 | 0 | 16,739 | 26.52 | – | – | – | – | 0.745 | 10.347 | 42.529 |
| scheduled | candidate | 5/6 | 0/6 | 203,374 | 626 | 0 | 0 | 16,898 | 23.59 | – | – | – | – | 0.724 | 1.639 | 30.062 |
| scheduled | tonic | 1/6 | 0/6 | 201,486 | 2,514 | 0 | 0 | 16,747 | 40.58 | – | – | – | – | 0.734 | 3.036 | 29.295 |
| overload | before | 0/6 | 0/6 | 254,926 | 45,074 | 0 | 0 | 21,010 | 23.38 | – | – | – | – | 0.628 | 1.764 | 16.380 |
| overload | candidate | 0/6 | 0/6 | 253,411 | 46,589 | 0 | 0 | 21,120 | 28.41 | – | – | – | – | 0.650 | 1.848 | 23.644 |
| overload | tonic | 0/6 | 0/6 | 240,620 | 59,380 | 0 | 0 | 19,793 | 30.62 | – | – | – | – | 0.628 | 2.211 | 27.552 |

## Valid pairs

Median paired ratios and wins. Above one favors candidate. Calls/s uses candidate divided by peer. Costs use peer divided by candidate. Each cell counts wins over the matched peer.

| Load | Peer | Pairs | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 6/6 | 1.003× (4) | 0.926× (2) | 0.880× (2) | 1.090× (5) | 0.995× (1) | 1.010× (4) |
| below | tonic | 6/6 | 1.022× (6) | 1.452× (6) | 1.350× (6) | 1.947× (5) | 1.009× (5) | 1.137× (6) |
| double | before | 6/6 | 0.995× (3) | 1.108× (4) | 1.013× (3) | 1.013× (3) | 1.007× (3) | 1.005× (3) |
| double | tonic | 6/6 | 1.051× (6) | 1.092× (5) | 1.594× (6) | 0.365× (0) | 1.251× (6) | 0.596× (0) |
| quad | before | 6/6 | 0.992× (2) | 0.976× (2) | 1.007× (4) | 0.985× (2) | 1.004× (4) | 0.984× (2) |
| quad | tonic | 6/6 | 1.060× (5) | 0.777× (2) | 1.553× (6) | 0.366× (0) | 1.380× (6) | 0.433× (0) |
| no-gap | before | 6/6 | 0.930× (2) | 1.012× (4) | 0.914× (2) | 1.058× (3) | 0.911× (2) | 1.060× (3) |
| no-gap | tonic | 6/6 | 1.129× (4) | 1.207× (4) | 1.062× (3) | 0.908× (2) | 1.061× (3) | 0.900× (2) |
| light | before | 0/6 | – | – | – | – | – | – |
| light | tonic | 0/6 | – | – | – | – | – | – |
| scheduled | before | 0/6 | – | – | – | – | – | – |
| scheduled | tonic | 0/6 | – | – | – | – | – | – |
| overload | before | 0/6 | – | – | – | – | – | – |
| overload | tonic | 0/6 | – | – | – | – | – | – |
