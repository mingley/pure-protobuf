Native codec · pbrs   Tonic codec · prost

### Client

| Work | pbrs-grpc | Tonic | Before | vs Tonic | vs Before | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| client_stream × 8 | 38,565 | 27,752 | 40,894 | 1.401× · 8/8 | 0.936× · 3/8 | 33.8 / 54.2 | 200.4 / 275.8 | 399.1 / 570.8 |

### Server

| Work | pbrs-grpc | Tonic | Before | vs Tonic | vs Before | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| client_stream × 8 | 27,296 | 27,752 | 30,640 | 1.015× · 5/8 | 0.906× · 3/8 | 29.5 / 38.2 | 278.8 / 275.8 | 585.7 / 570.8 |

### Pair

| Work | pbrs-grpc | Tonic | Before | vs Tonic | vs Before | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| client_stream × 8 | 42,119 | 27,752 | 46,934 | 1.636× · 8/8 | 0.950× · 3/8 | 47.2 / 91.2 | 183.9 / 275.8 | 390.1 / 570.8 |
