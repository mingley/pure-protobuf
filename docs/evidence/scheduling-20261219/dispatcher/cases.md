# Constant arrivals with a pinned dispatcher

[Method](README.md) · [Every run](runs.csv) · [Raw summaries](reports.jsonl.gz)

Six blocks per row. All time columns are ms. CPU includes the dispatcher. CPU and lag percentiles are medians. Peak is the worst single lag. Counts are totals. Ready runs schedule tasks without an RPC.

## 6,500 offers/s

| Client | Driver | Offered | Dispatched | Rejected | Missing | Completed | Complete runs | CPU | Lag p50 | Lag p99 | Peak | Pass | Both pass |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ready | default | 78,006 | 78,006 | 0 | 0 | 78,006 | 6/6 | 80.5 | 0.6154 | 2.0029 | 25.852 | – | – |
| ready | one | 78,006 | 78,006 | 0 | 0 | 78,006 | 6/6 | 75.6 | 0.6059 | 1.9770 | 13.442 | – | – |
| ready | pinned | 78,006 | 78,006 | 0 | 0 | 78,006 | 6/6 | 2002.8 | 0.0001 | 0.0636 | 46.121 | – | – |
| native | default | 78,006 | 78,006 | 0 | 0 | 78,006 | 6/6 | 477.2 | 0.6965 | 3.5837 | 16.947 | 0/6 | 0/6 |
| native | one | 78,006 | 78,006 | 0 | 0 | 78,006 | 6/6 | 327.2 | 0.6923 | 1.4785 | 21.323 | 0/6 | 0/6 |
| native | pinned | 78,006 | 78,006 | 0 | 0 | 78,006 | 6/6 | 2411.1 | 0.0013 | 0.2518 | 23.942 | 1/6 | 0/6 |
| tonic | default | 78,006 | 78,006 | 0 | 0 | 78,006 | 6/6 | 567.7 | 0.6780 | 1.5256 | 10.665 | 0/6 | 0/6 |
| tonic | one | 78,006 | 78,006 | 0 | 0 | 78,006 | 6/6 | 403.0 | 0.6792 | 1.4139 | 6.157 | 0/6 | 0/6 |
| tonic | pinned | 78,006 | 78,006 | 0 | 0 | 78,006 | 6/6 | 2519.0 | 0.0018 | 0.0298 | 5.260 | 1/6 | 0/6 |

## 17,000 offers/s

| Client | Driver | Offered | Dispatched | Rejected | Missing | Completed | Complete runs | CPU | Lag p50 | Lag p99 | Peak | Pass | Both pass |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ready | default | 204,000 | 203,841 | 159 | 0 | 203,841 | 5/6 | 112.9 | 0.5924 | 3.4010 | 40.021 | – | – |
| ready | one | 204,000 | 204,000 | 0 | 0 | 204,000 | 6/6 | 102.0 | 0.5793 | 1.6163 | 25.716 | – | – |
| ready | pinned | 204,000 | 204,000 | 0 | 0 | 204,000 | 6/6 | 2005.4 | 0.0001 | 0.0591 | 35.462 | – | – |
| native | default | 204,000 | 204,000 | 0 | 0 | 204,000 | 6/6 | 843.9 | 0.7150 | 1.7105 | 15.389 | 0/6 | 0/6 |
| native | one | 204,000 | 201,033 | 2,967 | 0 | 201,033 | 3/6 | 621.6 | 0.7501 | 3.6674 | 87.314 | 0/6 | 0/6 |
| native | pinned | 204,000 | 202,989 | 1,011 | 0 | 202,989 | 4/6 | 2805.7 | 0.0013 | 0.1228 | 53.178 | 0/6 | 0/6 |
| tonic | default | 204,000 | 203,852 | 148 | 0 | 203,852 | 5/6 | 1294.0 | 0.7073 | 1.8544 | 18.785 | 0/6 | 0/6 |
| tonic | one | 204,000 | 203,936 | 64 | 0 | 203,936 | 5/6 | 767.4 | 0.7454 | 1.8927 | 37.971 | 0/6 | 0/6 |
| tonic | pinned | 204,000 | 203,079 | 921 | 0 | 203,079 | 3/6 | 3094.2 | 0.0017 | 0.1248 | 38.949 | 1/6 | 0/6 |

## 25,000 offers/s

| Client | Driver | Offered | Dispatched | Rejected | Missing | Completed | Complete runs | CPU | Lag p50 | Lag p99 | Peak | Pass | Both pass |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ready | default | 300,000 | 299,780 | 220 | 0 | 299,780 | 4/6 | 132.3 | 0.5818 | 3.3823 | 25.341 | – | – |
| ready | one | 300,000 | 299,870 | 130 | 0 | 299,870 | 5/6 | 104.0 | 0.5757 | 1.3857 | 25.657 | – | – |
| ready | pinned | 300,000 | 300,000 | 0 | 0 | 300,000 | 6/6 | 1998.7 | 0.0001 | 1.3676 | 37.231 | – | – |
| native | default | 300,000 | 255,080 | 44,920 | 0 | 255,080 | 0/6 | 1183.6 | 0.6307 | 1.8596 | 19.179 | 0/6 | 0/6 |
| native | one | 300,000 | 260,734 | 39,266 | 0 | 260,734 | 0/6 | 759.1 | 0.7072 | 2.0230 | 11.397 | 0/6 | 0/6 |
| native | pinned | 300,000 | 251,976 | 48,024 | 0 | 251,976 | 0/6 | 2585.5 | 0.0005 | 0.2301 | 29.555 | 0/6 | 0/6 |
| tonic | default | 300,000 | 242,387 | 57,613 | 0 | 242,387 | 0/6 | 1491.1 | 0.6511 | 1.9283 | 7.393 | 0/6 | 0/6 |
| tonic | one | 300,000 | 251,011 | 48,989 | 0 | 251,011 | 0/6 | 911.4 | 0.7233 | 2.6292 | 16.944 | 0/6 | 0/6 |
| tonic | pinned | 300,000 | 248,153 | 51,847 | 0 | 248,153 | 0/6 | 2813.6 | 0.0014 | 0.0663 | 6.331 | 0/6 | 0/6 |

Pass requires every call and peak lag at most 10% of median completion latency. Both pass applies the same limit to the matching ready control. The CSV retains the latency diagnostics on complete runs, including failures of the lag check.
