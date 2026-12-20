# Scheduled load by endpoint

Medians of six independent two-second windows per arm, including stalls.
Counts sum all six. A pass requires zero errors, every offer successful and
end-to-end p99 at most 20 ms. CPU covers both warmup and measurement and
is divided by verified message pairs. Peak is the server process high-water
mark, including startup. [Protocol and scope](README.md) · [All reports](peer.jsonl.gz)

| Varied side | Mode | Proto B | Arm | Offers | Success | Errors | Overflow | p50 ms | p99 ms | Worst p99 ms | Lag p99 ms | Client µs/pair | Server µs/pair | Peak KiB | Pass |
|---|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| server | pipeline | 53 | before | 24000 | 23984 | 0 | 16 | 0.970 | 2.721 | 21.478 | 1.710 | 4.253 | 2.935 | 10396 | 5/6 |
| server | pipeline | 53 | after | 24000 | 24000 | 0 | 0 | 0.936 | 2.214 | 4.542 | 1.428 | 4.299 | 2.891 | 10570 | 6/6 |
| server | pipeline | 53 | tonic | 24000 | 24000 | 0 | 0 | 0.988 | 2.199 | 4.781 | 1.513 | 4.511 | 3.398 | 7996 | 6/6 |
| server | pipeline | 54 | before | 24000 | 24000 | 0 | 0 | 1.029 | 4.393 | 7.720 | 1.948 | 4.095 | 2.734 | 10356 | 6/6 |
| server | pipeline | 54 | after | 24000 | 23985 | 0 | 15 | 1.081 | 3.692 | 21.852 | 2.086 | 3.956 | 3.013 | 10586 | 5/6 |
| server | pipeline | 54 | tonic | 24000 | 24000 | 0 | 0 | 0.981 | 2.138 | 8.480 | 1.702 | 4.220 | 3.281 | 8090 | 6/6 |
| server | pipeline | 55 | before | 24000 | 23981 | 0 | 19 | 1.054 | 2.597 | 23.498 | 1.963 | 4.225 | 2.852 | 10358 | 5/6 |
| server | pipeline | 55 | after | 24000 | 24000 | 0 | 0 | 1.029 | 2.178 | 3.623 | 1.648 | 3.952 | 2.773 | 10690 | 6/6 |
| server | pipeline | 55 | tonic | 24000 | 23971 | 0 | 29 | 0.994 | 2.454 | 30.381 | 1.556 | 4.439 | 3.125 | 7994 | 5/6 |
| client | pipeline | 53 | before | 24000 | 24000 | 0 | 0 | 1.034 | 2.409 | 6.961 | 1.794 | 3.740 | 3.164 | 8120 | 6/6 |
| client | pipeline | 53 | after | 24000 | 24000 | 0 | 0 | 1.019 | 2.203 | 2.545 | 1.798 | 4.035 | 3.164 | 7976 | 6/6 |
| client | pipeline | 53 | tonic | 24000 | 24000 | 0 | 0 | 1.059 | 2.685 | 9.381 | 1.810 | 4.543 | 3.281 | 8176 | 6/6 |
| client | pipeline | 54 | before | 24000 | 23987 | 0 | 13 | 0.924 | 2.365 | 23.754 | 1.448 | 3.813 | 3.164 | 8160 | 4/6 |
| client | pipeline | 54 | after | 24000 | 23995 | 0 | 5 | 0.960 | 1.943 | 24.688 | 1.390 | 3.735 | 3.086 | 8038 | 5/6 |
| client | pipeline | 54 | tonic | 24000 | 23995 | 0 | 5 | 1.000 | 6.880 | 17.507 | 1.541 | 4.388 | 3.242 | 8104 | 5/6 |
| client | pipeline | 55 | before | 24000 | 23949 | 0 | 51 | 1.041 | 11.187 | 29.731 | 2.002 | 3.899 | 3.056 | 8192 | 3/6 |
| client | pipeline | 55 | after | 24000 | 24000 | 0 | 0 | 0.925 | 2.091 | 12.397 | 1.524 | 3.837 | 3.203 | 7948 | 6/6 |
| client | pipeline | 55 | tonic | 24000 | 23973 | 0 | 27 | 1.012 | 5.047 | 29.048 | 1.694 | 4.210 | 3.281 | 8086 | 5/6 |
| server | ping-pong | 54 | before | 6000 | 6000 | 0 | 0 | 2.139 | 4.839 | 13.855 | 1.813 | 30.635 | 13.906 | 9942 | 6/6 |
| server | ping-pong | 54 | after | 6000 | 6000 | 0 | 0 | 2.470 | 6.373 | 33.198 | 1.904 | 31.146 | 14.375 | 10090 | 5/6 |
| server | ping-pong | 54 | tonic | 6000 | 6000 | 0 | 0 | 2.634 | 6.720 | 25.268 | 1.749 | 31.931 | 23.125 | 7954 | 5/6 |
| client | ping-pong | 54 | before | 6000 | 6000 | 0 | 0 | 2.302 | 10.486 | 27.070 | 1.699 | 21.606 | 23.281 | 7968 | 4/6 |
| client | ping-pong | 54 | after | 6000 | 6000 | 0 | 0 | 1.941 | 11.165 | 31.555 | 1.633 | 21.501 | 25.312 | 7964 | 5/6 |
| client | ping-pong | 54 | tonic | 6000 | 6000 | 0 | 0 | 2.590 | 9.360 | 14.286 | 1.976 | 29.732 | 22.656 | 8026 | 6/6 |

Paired blocks with a lower value for the trial. A lower p99 alone can
coincide with dropped offers. Check completions and the budget above.

| Varied side | Mode | Proto B | p99 vs before | CPU vs before | p99 vs Tonic | CPU vs Tonic |
|---|---|---:|---:|---:|---:|---:|
| server | pipeline | 53 | 4/6 | 3/6 | 4/6 | 6/6 |
| server | pipeline | 54 | 2/6 | 2/6 | 2/6 | 5/6 |
| server | pipeline | 55 | 4/6 | 2/6 | 4/6 | 6/6 |
| client | pipeline | 53 | 6/6 | 3/6 | 4/6 | 6/6 |
| client | pipeline | 54 | 4/6 | 4/6 | 4/6 | 6/6 |
| client | pipeline | 55 | 5/6 | 3/6 | 4/6 | 5/6 |
| server | ping-pong | 54 | 1/6 | 1/6 | 3/6 | 5/6 |
| client | ping-pong | 54 | 3/6 | 1/6 | 2/6 | 6/6 |
