# Fixed-rate admission

Four blocks per launch condition. Timely means a complete launch with maximum
scheduling lag ≤ 10% of median completion latency. Each row includes both
servers and both intervals. The gate also checks CPU throttling and rate drift.

| Run | Slots | Gap (ms) | Scheduled | Offered | OK | Queue full | Timely / launches | Gate |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| fixed1 | 1 | 0 | 2,048 | 2,048 | 2,036 | 12 | 0/16 | Hold |
| fixed1 | 1 | 10 | 256 | 256 | 256 | 0 | 16/16 | Pass |
| fixed1 | 8 | 0 | 2,048 | 2,048 | 2,042 | 6 | 0/16 | Hold |
| fixed1 | 8 | 10 | 256 | 256 | 256 | 0 | 14/16 | Hold |
| fixed2 | 1 | 0 | 2,048 | 2,048 | 2,048 | 0 | 0/16 | Hold |
| fixed2 | 1 | 10 | 256 | 256 | 256 | 0 | 14/16 | Hold |
| fixed2 | 8 | 0 | 2,048 | 2,048 | 2,036 | 12 | 0/16 | Hold |
| fixed2 | 8 | 10 | 256 | 256 | 256 | 0 | 15/16 | Hold |

## Closed loop at achieved rates

Each value is the median of four launches. Latencies are launch p99s in µs,
CPU is process µs per completion. Arrows go from interval 61 to 16.
The rate ratio uses the median of the four paired ratios, 16 divided by 61.
The last column counts pairs where 16 improved both tails and rate.

| Run | Slots | Gap (ms) | Server | Calls per interval | RPC/s | Rate ratio | First | Final | Client CPU | Server CPU | All three |
| --- | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| closed1 | 1 | 0 | native | 8,192 | 28,008.8 → 27,771.8 | 0.961× | 450.1 → 418.2 | 553.0 → 509.9 | 29.7 → 30.7 | 37.0 → 38.9 | 2/4 |
| closed1 | 1 | 0 | tonic | 8,192 | 28,590.3 → 31,131.6 | 0.987× | 447.1 → 472.0 | 591.0 → 583.9 | 39.7 → 37.3 | 44.2 → 41.4 | 1/4 |
| closed1 | 1 | 10 | native | 256 | 237.5 → 236.3 | 0.995× | 538.6 → 435.4 | 34,299.7 → 34,438.9 | 139.9 → 139.9 | 160.0 → 167.9 | 1/4 |
| closed1 | 1 | 10 | tonic | 256 | 236.8 → 234.6 | 0.990× | 505.9 → 543.3 | 34,346.9 → 36,352.9 | 136.5 → 169.8 | 163.5 → 202.9 | 1/4 |
| closed1 | 8 | 0 | native | 8,192 | 31,437.1 → 30,283.7 | 0.989× | 702.4 → 1,154.6 | 735.7 → 1,203.3 | 37.0 → 34.3 | 37.0 → 38.1 | 1/4 |
| closed1 | 8 | 0 | tonic | 8,192 | 35,532.2 → 35,626.5 | 0.932× | 1,199.2 → 475.3 | 1,208.4 → 519.3 | 32.0 → 30.0 | 31.5 → 34.5 | 1/4 |
| closed1 | 8 | 10 | native | 256 | 232.0 → 237.0 | 1.020× | 846.0 → 543.9 | 38,964.3 → 34,517.9 | 179.0 → 142.9 | 170.9 → 154.8 | 2/4 |
| closed1 | 8 | 10 | tonic | 256 | 236.9 → 235.5 | 0.996× | 549.0 → 874.3 | 34,352.6 → 34,665.5 | 121.6 → 144.8 | 176.1 → 191.1 | 1/4 |
| closed2 | 1 | 0 | native | 8,192 | 29,307.8 → 26,046.8 | 0.920× | 455.7 → 572.8 | 548.7 → 686.4 | 30.3 → 32.2 | 37.4 → 39.9 | 1/4 |
| closed2 | 1 | 0 | tonic | 8,192 | 27,347.0 → 28,922.2 | 1.082× | 454.5 → 512.1 | 613.5 → 645.7 | 41.0 → 39.3 | 45.5 → 43.6 | 1/4 |
| closed2 | 1 | 10 | native | 256 | 237.3 → 235.9 | 0.995× | 430.6 → 432.4 | 34,424.0 → 34,292.6 | 150.6 → 138.7 | 159.0 → 141.4 | 1/4 |
| closed2 | 1 | 10 | tonic | 256 | 235.1 → 235.3 | 1.002× | 678.4 → 823.5 | 34,749.1 → 36,112.5 | 187.1 → 201.2 | 189.8 → 185.3 | 1/4 |
| closed2 | 8 | 0 | native | 8,192 | 42,211.7 → 38,057.2 | 1.019× | 876.0 → 709.8 | 927.5 → 782.8 | 29.1 → 32.0 | 27.4 → 31.4 | 1/4 |
| closed2 | 8 | 0 | tonic | 8,192 | 44,492.8 → 46,797.4 | 1.028× | 400.6 → 428.1 | 423.2 → 462.3 | 25.4 → 28.2 | 27.9 → 29.0 | 0/4 |
| closed2 | 8 | 10 | native | 256 | 237.0 → 236.4 | 1.001× | 435.6 → 1,034.8 | 34,389.2 → 34,598.1 | 137.9 → 144.9 | 142.2 → 163.1 | 0/4 |
| closed2 | 8 | 10 | tonic | 256 | 236.2 → 236.6 | 1.004× | 367.5 → 1,392.3 | 34,297.4 → 35,065.3 | 153.2 → 164.0 | 161.1 → 219.7 | 0/4 |
