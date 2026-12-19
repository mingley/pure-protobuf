# Tonic comparisons at equal connection counts

[Changing only the connection count](connections.md) · [Build and replay](README.md#replaying-the-transport-comparisons)

At 41c2c2a1, both endpoint processes use two workers and Prost 0.14.4.
Each workload has eight paired blocks and eight calls in flight in total.
For client comparisons the server stays on Tonic 0.14.6. For server
comparisons the client stays on Tonic. The pair changes both endpoints.

The first two columns of numbers show median RPC/s. The ratio compares
rates within each block and counts wins. CPU per call and latency list
pbrs-grpc first, then Tonic. CPU uses process counters during the run
including warmup, summed for pairs. The [connection count table](connections.md)
uses child resource usage for client CPU. p99 requires 10,000 measured
calls in a block. These closed-loop runs do not establish latency at a
scheduled arrival rate.

## One connection

[Samples](pool-1.csv)

Native codec · prost   Tonic codec · prost

### Client

| Work | pbrs-grpc | Tonic | vs Tonic | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| unary × 1 | 42,374 | 32,417 | 1.384× · 8/8 | 26.9 / 42.4 | 182.0 / 226.3 | 378.7 / 565.2 |
| server_stream × 2 | 39,818 | 31,472 | 1.323× · 7/8 | 28.1 / 43.9 | 185.8 / 239.8 | 475.0 / 455.9 |
| server_stream × 4 | 36,021 | 31,448 | 1.137× · 6/8 | 32.3 / 46.4 | 207.7 / 244.8 | 473.5 / 462.0 |
| server_stream × 8 | 33,037 | 26,836 | 1.241× · 7/8 | 35.7 / 58.3 | 233.5 / 286.5 | 564.1 / 550.7 |
| server_stream × 128 | 4,207 | 4,098 | 1.054× · 6/8 | 173.3 / 288.1 | 1,834.9 / 1,856.9 | — |
| client_stream × 8 | 37,973 | 33,577 | 1.178× · 7/8 | 31.1 / 39.1 | 189.4 / 223.7 | 466.5 / 518.7 |
| client_stream × 128 | 6,613 | 6,613 | 1.201× · 7/8 | 212.4 / 222.2 | 1,142.5 / 1,193.8 | — |
| bidi × 8 | 8,060 | 7,778 | 0.983× · 4/8 | 153.8 / 200.2 | 964.1 / 1,013.6 | — |
| bidi_pipelined × 128 | 3,711 | 3,337 | 1.042× · 5/8 | 324.7 / 380.9 | 2,104.0 / 2,356.3 | — |

### Server

| Work | pbrs-grpc | Tonic | vs Tonic | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| unary × 1 | 38,435 | 32,417 | 1.207× · 6/8 | 28.1 / 40.3 | 198.3 / 226.3 | 445.4 / 565.2 |
| server_stream × 2 | 30,896 | 31,472 | 0.958× · 3/8 | 40.0 / 43.0 | 245.3 / 239.8 | 471.2 / 455.9 |
| server_stream × 4 | 32,039 | 31,448 | 1.016× · 5/8 | 36.3 / 37.8 | 243.3 / 244.8 | 451.0 / 462.0 |
| server_stream × 8 | 27,495 | 26,836 | 1.005× · 4/8 | 47.6 / 38.1 | 281.8 / 286.5 | 568.7 / 550.7 |
| server_stream × 128 | 5,742 | 4,098 | 1.402× · 8/8 | 261.2 / 363.8 | 1,320.4 / 1,856.9 | — |
| client_stream × 8 | 30,968 | 33,577 | 0.953× · 3/8 | 26.2 / 39.1 | 225.8 / 223.7 | 594.4 / 518.7 |
| client_stream × 128 | 5,767 | 6,613 | 0.898× · 3/8 | 107.4 / 195.3 | 1,358.0 / 1,193.8 | — |
| bidi × 8 | 7,796 | 7,778 | 1.089× · 5/8 | 161.1 / 153.8 | 974.8 / 1,013.6 | — |
| bidi_pipelined × 128 | 3,639 | 3,337 | 1.067× · 5/8 | 410.2 / 429.7 | 2,077.9 / 2,356.3 | — |

### Pair

| Work | pbrs-grpc | Tonic | vs Tonic | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| unary × 1 | 60,691 | 32,417 | 1.862× · 8/8 | 30.8 / 82.1 | 121.7 / 226.3 | 289.3 / 565.2 |
| server_stream × 2 | 37,639 | 31,472 | 1.123× · 8/8 | 69.6 / 84.2 | 205.2 / 239.8 | 458.3 / 455.9 |
| server_stream × 4 | 36,559 | 31,448 | 1.150× · 7/8 | 66.5 / 85.4 | 212.5 / 244.8 | 438.2 / 462.0 |
| server_stream × 8 | 32,870 | 26,836 | 1.241× · 8/8 | 70.5 / 96.4 | 233.5 / 286.5 | 442.5 / 550.7 |
| server_stream × 128 | 5,367 | 4,098 | 1.310× · 7/8 | 407.7 / 598.1 | 1,384.2 / 1,856.9 | — |
| client_stream × 8 | 50,375 | 33,577 | 1.394× · 8/8 | 40.3 / 77.5 | 134.1 / 223.7 | 385.7 / 518.7 |
| client_stream × 128 | 6,426 | 6,613 | 1.018× · 4/8 | 312.5 / 415.0 | 1,121.5 / 1,193.8 | — |
| bidi × 8 | 8,173 | 7,778 | 1.062× · 7/8 | 271.0 / 346.7 | 963.9 / 1,013.6 | — |
| bidi_pipelined × 128 | 7,259 | 3,337 | 1.744× · 8/8 | 427.2 / 849.6 | 932.3 / 2,356.3 | — |

## Four connections

[Samples](pool-4.csv)

Native codec · prost   Tonic codec · prost

### Client

| Work | pbrs-grpc | Tonic | vs Tonic | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| unary × 1 | 86,095 | 51,195 | 1.722× · 6/8 | 19.2 / 37.2 | 88.0 / 151.4 | 198.3 / 314.7 |
| server_stream × 2 | 62,612 | 49,803 | 1.191× · 6/8 | 26.2 / 34.5 | 120.3 / 151.9 | 276.9 / 339.5 |
| server_stream × 4 | 62,265 | 47,195 | 1.339× · 7/8 | 26.9 / 41.2 | 118.4 / 163.5 | 288.7 / 333.3 |
| server_stream × 8 | 51,001 | 40,510 | 1.284× · 7/8 | 31.4 / 45.2 | 146.9 / 183.2 | 335.1 / 446.9 |
| server_stream × 128 | 9,376 | 8,732 | 0.990× · 4/8 | 141.6 / 178.2 | 846.6 / 892.0 | — |
| client_stream × 8 | 90,443 | 39,640 | 2.056× · 8/8 | 17.1 / 45.2 | 83.7 / 194.6 | 220.1 / 462.0 |
| client_stream × 128 | 15,876 | 14,045 | 1.192× · 6/8 | 127.0 / 141.6 | 476.8 / 538.9 | — |
| bidi × 8 | 13,187 | 12,763 | 1.013× · 4/8 | 134.3 / 156.2 | 599.3 / 616.1 | — |
| bidi_pipelined × 128 | 5,051 | 4,977 | 1.013× · 4/8 | 346.7 / 351.6 | 1,519.2 / 1,526.3 | — |

### Server

| Work | pbrs-grpc | Tonic | vs Tonic | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| unary × 1 | 51,293 | 51,195 | 1.073× · 5/8 | 19.5 / 28.7 | 152.6 / 151.4 | 304.3 / 314.7 |
| server_stream × 2 | 48,307 | 49,803 | 1.062× · 4/8 | 27.5 / 35.4 | 156.0 / 151.9 | 336.1 / 339.5 |
| server_stream × 4 | 51,546 | 47,195 | 1.093× · 5/8 | 25.9 / 37.5 | 142.6 / 163.5 | 339.6 / 333.3 |
| server_stream × 8 | 39,500 | 40,510 | 0.993× · 4/8 | 31.7 / 35.1 | 184.2 / 183.2 | 422.9 / 446.9 |
| server_stream × 128 | 8,549 | 8,732 | 0.972× · 4/8 | 219.7 / 229.5 | 933.4 / 892.0 | — |
| client_stream × 8 | 58,755 | 39,640 | 1.270× · 8/8 | 21.4 / 28.7 | 125.0 / 194.6 | 314.2 / 462.0 |
| client_stream × 128 | 11,737 | 14,045 | 0.929× · 3/8 | 83.0 / 114.7 | 631.0 / 538.9 | — |
| bidi × 8 | 12,556 | 12,763 | 0.966× · 2/8 | 109.9 / 141.6 | 626.8 / 616.1 | — |
| bidi_pipelined × 128 | 4,985 | 4,977 | 0.998× · 4/8 | 371.1 / 378.4 | 1,561.3 / 1,526.3 | — |

### Pair

| Work | pbrs-grpc | Tonic | vs Tonic | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| unary × 1 | 95,002 | 51,195 | 1.720× · 8/8 | 29.0 / 63.5 | 78.4 / 151.4 | 201.2 / 314.7 |
| server_stream × 2 | 77,117 | 49,803 | 1.571× · 6/8 | 46.1 / 72.3 | 98.1 / 151.9 | 222.6 / 339.5 |
| server_stream × 4 | 71,888 | 47,195 | 1.481× · 8/8 | 48.8 / 74.8 | 103.2 / 163.5 | 231.8 / 333.3 |
| server_stream × 8 | 68,387 | 40,510 | 1.800× · 8/8 | 51.9 / 81.8 | 112.8 / 183.2 | 258.7 / 446.9 |
| server_stream × 128 | 6,583 | 8,732 | 0.771× · 1/8 | 390.6 / 390.6 | 1,145.4 / 892.0 | — |
| client_stream × 8 | 91,477 | 39,640 | 2.119× · 8/8 | 34.2 / 72.6 | 82.2 / 194.6 | 215.8 / 462.0 |
| client_stream × 128 | 10,791 | 14,045 | 0.874× · 3/8 | 283.2 / 261.2 | 709.6 / 538.9 | — |
| bidi × 8 | 14,103 | 12,763 | 1.149× · 6/8 | 239.3 / 285.6 | 541.6 / 616.1 | — |
| bidi_pipelined × 128 | 5,318 | 4,977 | 1.038× · 4/8 | 578.6 / 722.7 | 1,433.3 / 1,526.3 | — |
