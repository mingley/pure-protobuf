Native codec · prost   Tonic codec · prost

### Client

| Work | pbrs-grpc | Tonic | Before | vs Tonic | vs Before | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| client_stream × 8 | 41,169 | 28,052 | 41,151 | 1.455× · 8/8 | 0.942× · 3/8 | 27.5 / 51.1 | 181.3 / 271.0 | 402.9 / 568.6 |

### Server

| Work | pbrs-grpc | Tonic | Before | vs Tonic | vs Before | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| client_stream × 8 | 29,097 | 28,052 | 31,972 | 1.055× · 5/8 | 0.948× · 3/8 | 30.2 / 38.8 | 262.6 / 271.0 | 570.6 / 568.6 |

### Pair

| Work | pbrs-grpc | Tonic | Before | vs Tonic | vs Before | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| client_stream × 8 | 52,113 | 28,052 | 50,663 | 1.873× · 8/8 | 0.987× · 4/8 | 39.5 / 89.1 | 133.3 / 271.0 | 380.0 / 568.6 |
