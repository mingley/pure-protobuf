# Stream admission by arrival order

Six two-second blocks per case. Counts are totals. Percentiles and tail shares are medians of the six within-run values. See the [method](README.md).

| Load | Attempts | No ID | Blocked with ID | Overtaken | Younger IDs p50 | p99 | Repolls p99 | Tail check to ID | Tail younger IDs p50 | Failed RPCs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| below | 130,430 | 0 | 0 | 0 | — | — | — | 0.01% | 0.0 | 0 |
| double | 249,539 | 0 | 187,640 | 183,604 | 100.0 | 1,191.5 | 71.0 | 97.90% | 1,295.0 | 0 |
| quad | 249,835 | 0 | 225,935 | 220,835 | 194.0 | 2,935.5 | 150.5 | 98.97% | 3,391.0 | 0 |
| no-gap | 711,186 | 0 | 490,525 | 481,174 | 89.5 | 907.5 | 21.0 | 75.14% | 798.5 | 0 |
