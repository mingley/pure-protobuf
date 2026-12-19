# Streaming against a fixed Tonic server

All runs, including failures. Latencies are ms. CPU is µs per successful call. Counts are sums. Rates, CPU and quantiles are medians of six runs. Peak lag is the worst lag in any run. We report latency only when all six runs passed. Scheduled runs must complete every call and keep maximum lag at or below 10% of median completion time.

| Load | Client | Complete | Valid | Success | Rejected | Failed | Missing | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 | Lag p50 | Lag p99 | Peak lag |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 6/6 | 6/6 | 130,277 | 0 | 0 | 0 | 10,788 | 23.85 | 0.491 | 1.837 | 11.730 | 13.702 | – | – | – |
| below | challenge | 6/6 | 6/6 | 130,853 | 0 | 0 | 0 | 10,855 | 20.20 | 0.437 | 1.329 | 11.681 | 13.321 | – | – | – |
| below | tonic | 6/6 | 6/6 | 129,329 | 0 | 0 | 0 | 10,709 | 29.68 | 0.638 | 2.388 | 11.822 | 13.935 | – | – | – |
| double | before | 6/6 | 6/6 | 254,214 | 0 | 0 | 0 | 20,926 | 22.94 | 8.155 | 66.322 | 19.582 | 77.759 | – | – | – |
| double | challenge | 6/6 | 6/6 | 251,914 | 0 | 0 | 0 | 20,889 | 19.30 | 1.894 | 41.943 | 13.610 | 53.788 | – | – | – |
| double | tonic | 6/6 | 6/6 | 242,557 | 0 | 0 | 0 | 19,925 | 26.54 | 13.484 | 28.115 | 24.715 | 44.734 | – | – | – |
| quad | before | 6/6 | 6/6 | 258,265 | 0 | 0 | 0 | 21,035 | 30.10 | 25.147 | 172.201 | 36.532 | 183.499 | – | – | – |
| quad | challenge | 6/6 | 6/6 | 257,216 | 0 | 0 | 0 | 20,889 | 21.67 | 1.754 | 97.956 | 13.302 | 109.257 | – | – | – |
| quad | tonic | 6/6 | 6/6 | 244,936 | 0 | 0 | 0 | 19,905 | 27.57 | 38.783 | 59.784 | 50.131 | 71.804 | – | – | – |
| no-gap | before | 6/6 | 6/6 | 837,122 | 0 | 0 | 0 | 68,193 | 18.48 | 6.276 | 23.409 | 6.341 | 23.596 | – | – | – |
| no-gap | challenge | 6/6 | 6/6 | 725,883 | 0 | 0 | 0 | 59,921 | 20.76 | 6.699 | 25.703 | 6.850 | 26.079 | – | – | – |
| no-gap | tonic | 6/6 | 6/6 | 695,570 | 0 | 0 | 0 | 59,694 | 24.15 | 8.181 | 18.732 | 8.321 | 18.889 | – | – | – |
| light | before | 5/6 | 0/6 | 77,769 | 237 | 0 | 0 | 6,462 | 33.98 | – | – | – | – | 0.698 | 1.423 | 64.883 |
| light | challenge | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,462 | 34.03 | – | – | – | – | 0.706 | 1.788 | 26.277 |
| light | tonic | 6/6 | 0/6 | 78,006 | 0 | 0 | 0 | 6,461 | 43.72 | – | – | – | – | 0.696 | 1.514 | 21.404 |
| scheduled | before | 5/6 | 0/6 | 203,938 | 62 | 0 | 0 | 16,880 | 24.70 | – | – | – | – | 0.714 | 1.673 | 14.353 |
| scheduled | challenge | 5/6 | 0/6 | 203,976 | 24 | 0 | 0 | 16,855 | 24.39 | – | – | – | – | 0.727 | 1.783 | 28.709 |
| scheduled | tonic | 4/6 | 0/6 | 201,464 | 2,536 | 0 | 0 | 16,808 | 31.79 | – | – | – | – | 0.707 | 5.693 | 73.634 |
| overload | before | 0/6 | 0/6 | 252,076 | 47,924 | 0 | 0 | 20,819 | 25.90 | – | – | – | – | 0.644 | 2.926 | 22.437 |
| overload | challenge | 0/6 | 0/6 | 250,208 | 49,792 | 0 | 0 | 20,652 | 22.39 | – | – | – | – | 0.620 | 5.067 | 27.578 |
| overload | tonic | 0/6 | 0/6 | 235,089 | 64,911 | 0 | 0 | 19,681 | 35.85 | – | – | – | – | 0.659 | 3.513 | 59.049 |

## Valid pairs

Median paired ratios and wins. Above one favors challenge. Calls/s uses challenge divided by peer. Costs use peer divided by challenge. Each cell counts wins over the matched peer.

| Load | Peer | Pairs | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | before | 6/6 | 1.006× (4) | 1.243× (4) | 1.077× (4) | 1.112× (3) | 1.006× (5) | 1.027× (4) |
| below | tonic | 6/6 | 1.015× (5) | 1.541× (6) | 1.416× (6) | 1.542× (5) | 1.013× (5) | 1.032× (5) |
| double | before | 6/6 | 0.991× (2) | 1.192× (5) | 4.622× (6) | 1.578× (6) | 1.425× (6) | 1.423× (6) |
| double | tonic | 6/6 | 1.036× (6) | 1.376× (5) | 7.234× (6) | 0.598× (1) | 1.812× (6) | 0.757× (1) |
| quad | before | 6/6 | 0.992× (1) | 1.422× (6) | 14.337× (6) | 1.753× (6) | 2.728× (6) | 1.676× (6) |
| quad | tonic | 6/6 | 1.051× (6) | 1.356× (6) | 22.321× (6) | 0.616× (0) | 3.749× (6) | 0.663× (0) |
| no-gap | before | 6/6 | 0.906× (1) | 0.968× (3) | 1.015× (3) | 0.941× (1) | 1.010× (3) | 0.937× (1) |
| no-gap | tonic | 6/6 | 1.015× (4) | 1.174× (5) | 1.235× (6) | 0.728× (0) | 1.228× (5) | 0.732× (0) |
| light | before | 0/6 | – | – | – | – | – | – |
| light | tonic | 0/6 | – | – | – | – | – | – |
| scheduled | before | 0/6 | – | – | – | – | – | – |
| scheduled | tonic | 0/6 | – | – | – | – | – | – |
| overload | before | 0/6 | – | – | – | – | – | – |
| overload | tonic | 0/6 | – | – | – | – | – | – |
