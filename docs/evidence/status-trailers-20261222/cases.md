# Native and Tonic servers with a fixed Tonic client

Local dev-loop measurements. [Method and limits](README.md).

Binary SHA-256 for both controls and Tonic, then for the candidate.

- `c3d59260d6de9ee91e8f00c3281a6df9464e617e40f73b695ceafaba197a28e7`
- `80c9972400dcb1af384d7562bbefb27e8732a9b4a53f8235fe728e40a9590106`

Eight 1.25 s windows per cell. Totals include all eight windows. Other columns
show medians of run summaries, plus the highest observed run p99. Latencies
are in µs from the scheduled arrival. First is first response p99. CPU is
process µs per success. RSS is peak server MiB. QPS includes drain time.
Drops are client admission overflows. Latencies include failed dispatches.

| Case | Server | Offered | OK | Failed | Drops | QPS | p50 | p99 | Worst p99 | First | Lag p99 | Client CPU | Server CPU | RSS |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| empty | before | 141469 | 141469 | 0 | 0 | 14452 | 65.9 | 131.1 | 223.1 | – | 0.0 | 58.11 | 22.99 | 9.7 |
| empty | after | 138025 | 138025 | 0 | 0 | 13797 | 68.3 | 135.6 | 217.7 | – | 0.0 | 61.84 | 23.74 | 8.6 |
| empty | repeat | 136295 | 136295 | 0 | 0 | 13795 | 70.4 | 141.5 | 170.5 | – | 0.0 | 60.40 | 24.51 | 9.9 |
| empty | tonic | 132513 | 132513 | 0 | 0 | 13118 | 70.6 | 141.9 | 166.9 | – | 0.0 | 59.52 | 28.44 | 7.6 |
| unary | before | 378757 | 378757 | 0 | 0 | 37521 | 210.4 | 396.4 | 460.9 | – | 0.0 | 41.01 | 23.47 | 9.9 |
| unary | after | 369040 | 369040 | 0 | 0 | 34122 | 227.9 | 409.3 | 503.4 | – | 0.0 | 45.67 | 24.11 | 9.1 |
| unary | repeat | 349774 | 349774 | 0 | 0 | 33405 | 232.6 | 414.6 | 455.7 | – | 0.0 | 47.98 | 27.41 | 10.1 |
| unary | tonic | 330163 | 330163 | 0 | 0 | 31944 | 241.4 | 434.3 | 488.2 | – | 0.0 | 49.08 | 37.22 | 7.9 |
| generated | before | 343233 | 343233 | 0 | 0 | 33146 | 226.1 | 458.4 | 642.3 | – | 0.0 | 45.28 | 24.88 | 10.3 |
| generated | after | 349696 | 349696 | 0 | 0 | 34347 | 222.8 | 422.5 | 675.7 | – | 0.0 | 43.74 | 27.95 | 9.1 |
| generated | repeat | 341537 | 341537 | 0 | 0 | 33028 | 234.6 | 439.6 | 457.8 | – | 0.0 | 47.59 | 28.23 | 10.4 |
| generated | tonic | 307631 | 307631 | 0 | 0 | 30905 | 243.0 | 448.7 | 495.9 | – | 0.0 | 49.62 | 40.17 | 8.1 |
| tls | before | 326089 | 326089 | 0 | 0 | 33105 | 224.8 | 464.6 | 773.6 | – | 0.0 | 41.94 | 31.63 | 11.4 |
| tls | after | 344429 | 344429 | 0 | 0 | 32364 | 231.3 | 480.4 | 515.2 | – | 0.0 | 43.21 | 29.21 | 10.7 |
| tls | repeat | 361598 | 361598 | 0 | 0 | 36960 | 202.0 | 422.1 | 582.6 | – | 0.0 | 39.21 | 28.18 | 11.3 |
| tls | tonic | 318835 | 318835 | 0 | 0 | 30177 | 250.0 | 506.2 | 534.9 | – | 0.0 | 50.06 | 38.76 | 9.3 |
| stream | before | 484803 | 484803 | 0 | 0 | 42371 | 751.1 | 1239.0 | 2568.0 | 1230.9 | 0.0 | 34.20 | 29.16 | 10.4 |
| stream | after | 427028 | 427028 | 0 | 0 | 40542 | 774.4 | 1275.6 | 1545.8 | 1266.1 | 0.0 | 35.50 | 30.74 | 9.4 |
| stream | repeat | 423475 | 423475 | 0 | 0 | 40754 | 771.3 | 1355.4 | 1580.0 | 1345.2 | 0.0 | 29.48 | 33.48 | 10.3 |
| stream | tonic | 428274 | 428274 | 0 | 0 | 41501 | 729.9 | 1308.8 | 1543.4 | 1243.4 | 0.0 | 37.82 | 33.39 | 8.6 |
| upload | before | 295979 | 295979 | 0 | 0 | 29581 | 259.5 | 546.3 | 606.8 | – | 0.0 | 50.76 | 31.30 | 9.9 |
| upload | after | 312188 | 312188 | 0 | 0 | 33086 | 212.5 | 538.5 | 775.1 | – | 0.0 | 41.86 | 29.94 | 8.9 |
| upload | repeat | 314206 | 314206 | 0 | 0 | 31139 | 224.5 | 528.9 | 596.4 | – | 0.0 | 46.26 | 26.90 | 9.9 |
| upload | tonic | 286559 | 286559 | 0 | 0 | 28703 | 261.0 | 540.3 | 706.6 | – | 0.0 | 49.12 | 39.46 | 8.2 |
| ping | before | 82207 | 82207 | 0 | 0 | 7365 | 1054.2 | 1693.4 | 2494.7 | – | 0.0 | 168.70 | 169.02 | 10.2 |
| ping | after | 79054 | 79054 | 0 | 0 | 7350 | 1047.1 | 1495.1 | 2274.0 | – | 0.0 | 181.37 | 164.87 | 9.2 |
| ping | repeat | 74089 | 74089 | 0 | 0 | 7441 | 1022.7 | 1635.9 | 2433.0 | – | 0.0 | 172.84 | 163.67 | 10.3 |
| ping | tonic | 75589 | 75589 | 0 | 0 | 7464 | 1014.0 | 1668.1 | 3342.0 | – | 0.0 | 186.48 | 174.32 | 8.5 |
| constant | before | 100000 | 98944 | 0 | 1056 | 9990 | 1026.5 | 2151.8 | 2375.2 | – | 1568.5 | 44.29 | 23.13 | 10.2 |
| constant | after | 100000 | 97925 | 0 | 2075 | 9864 | 1044.5 | 2039.7 | 65019.5 | – | 1614.3 | 41.16 | 20.66 | 9.3 |
| constant | repeat | 100000 | 98233 | 0 | 1767 | 9991 | 1043.1 | 2087.4 | 64860.2 | – | 1602.6 | 42.20 | 20.80 | 10.0 |
| constant | tonic | 100000 | 97408 | 0 | 2592 | 9987 | 1059.0 | 2119.4 | 56134.3 | – | 1601.9 | 41.96 | 25.60 | 8.3 |
| delayed | before | 65008 | 63975 | 801 | 232 | 6436 | 11859.1 | 13442.7 | 97677.6 | 1803.4 | 1437.4 | 44.28 | 37.02 | 11.0 |
| delayed | after | 65008 | 63777 | 1062 | 169 | 6439 | 11881.8 | 17939.6 | 102655.3 | 4170.7 | 3158.2 | 46.22 | 38.76 | 10.2 |
| delayed | repeat | 65008 | 62182 | 1510 | 1316 | 6438 | 11856.5 | 14677.9 | 258044.7 | 1867.0 | 1504.2 | 43.63 | 37.44 | 11.2 |
| delayed | tonic | 65008 | 64550 | 0 | 458 | 6438 | 11920.2 | 13430.7 | 138025.7 | 1767.5 | 1438.2 | 43.48 | 39.25 | 9.5 |
| overload | before | 250000 | 201796 | 19076 | 29128 | 20279 | 21153.8 | 25638.0 | 110674.9 | 14182.9 | 1826.6 | 33.02 | 27.17 | 14.1 |
| overload | after | 250000 | 195014 | 19819 | 35167 | 19555 | 21614.0 | 50690.3 | 99529.2 | 29062.9 | 15132.6 | 33.11 | 29.87 | 13.1 |
| overload | repeat | 250000 | 201277 | 16621 | 32102 | 20095 | 21885.5 | 27537.2 | 98241.8 | 16970.9 | 5020.8 | 34.45 | 26.33 | 14.0 |
| overload | tonic | 250000 | 200938 | 0 | 49062 | 19775 | 23662.2 | 29852.1 | 34090.2 | 18776.9 | 1868.4 | 38.61 | 23.64 | 12.9 |

## Scheduled windows

A window passes this screen if every offer succeeds and maximum lag
is at most 10% of its end-to-end p50. Counts include all eight windows.

| Case | Server | All offers succeeded | Passed | Worst lag (µs) |
|---|---|---:|---:|---:|
| constant | before | 6 | 0 | 41549.0 |
| constant | after | 4 | 0 | 70745.5 |
| constant | repeat | 6 | 0 | 72690.1 |
| constant | tonic | 4 | 0 | 61092.9 |
| delayed | before | 5 | 0 | 76377.7 |
| delayed | after | 5 | 0 | 82406.5 |
| delayed | repeat | 5 | 0 | 120598.8 |
| delayed | tonic | 7 | 0 | 82284.0 |
| overload | before | 0 | 0 | 86140.7 |
| overload | after | 0 | 0 | 81859.9 |
| overload | repeat | 0 | 0 | 53535.3 |
| overload | tonic | 0 | 0 | 13524.6 |

## Paired ratios

Each cell gives the median left/right ratio and the count of strictly better
windows for the left side out of eight. Higher QPS and lower CPU and p99 help.
The final pair runs identical code. Scheduled QPS can be limited by the offer
rate. Check drops and lag alongside latency.

| Case | Left / right | QPS | Server CPU | p99 | First p99 |
|---|---|---:|---:|---:|---:|
| empty | after / before | 1.002 (4) | 1.005 (3) | 0.998 (4) | – |
| empty | after / repeat | 1.028 (4) | 0.997 (4) | 0.881 (5) | – |
| empty | after / tonic | 1.016 (4) | 0.840 (7) | 0.926 (5) | – |
| empty | repeat / before | 1.004 (4) | 1.002 (4) | 1.102 (2) | – |
| unary | after / before | 0.937 (4) | 0.995 (4) | 1.024 (4) | – |
| unary | after / repeat | 1.030 (5) | 0.939 (6) | 0.962 (5) | – |
| unary | after / tonic | 1.112 (5) | 0.641 (8) | 0.939 (6) | – |
| unary | repeat / before | 0.965 (4) | 1.074 (4) | 1.025 (3) | – |
| generated | after / before | 1.064 (5) | 1.054 (3) | 0.932 (6) | – |
| generated | after / repeat | 1.049 (7) | 1.003 (4) | 0.980 (5) | – |
| generated | after / tonic | 1.114 (7) | 0.745 (8) | 0.975 (5) | – |
| generated | repeat / before | 1.011 (4) | 1.173 (2) | 0.952 (7) | – |
| tls | after / before | 1.065 (6) | 0.894 (5) | 0.897 (6) | – |
| tls | after / repeat | 0.988 (3) | 1.056 (1) | 1.033 (3) | – |
| tls | after / tonic | 1.057 (6) | 0.803 (8) | 0.958 (6) | – |
| tls | repeat / before | 1.082 (7) | 0.858 (7) | 0.883 (7) | – |
| stream | after / before | 0.977 (3) | 1.004 (4) | 1.033 (3) | 1.031 (3) |
| stream | after / repeat | 1.020 (4) | 0.909 (6) | 0.938 (5) | 0.938 (5) |
| stream | after / tonic | 0.998 (4) | 1.023 (3) | 0.962 (5) | 1.000 (4) |
| stream | repeat / before | 0.948 (2) | 1.149 (2) | 1.085 (3) | 1.088 (3) |
| upload | after / before | 1.035 (5) | 0.984 (5) | 1.034 (3) | – |
| upload | after / repeat | 0.973 (3) | 1.048 (4) | 0.974 (5) | – |
| upload | after / tonic | 1.166 (5) | 0.740 (7) | 0.939 (5) | – |
| upload | repeat / before | 1.077 (6) | 0.902 (6) | 1.000 (4) | – |
| ping | after / before | 1.009 (4) | 1.017 (4) | 0.978 (5) | – |
| ping | after / repeat | 1.080 (4) | 0.958 (5) | 0.999 (4) | – |
| ping | after / tonic | 1.030 (5) | 0.921 (6) | 1.068 (3) | – |
| ping | repeat / before | 0.864 (3) | 1.155 (3) | 1.051 (3) | – |
| constant | after / before | 0.987 (3) | 1.099 (3) | 1.040 (4) | – |
| constant | after / repeat | 1.000 (4) | 1.051 (4) | 1.018 (3) | – |
| constant | after / tonic | 1.000 (4) | 0.744 (6) | 1.004 (4) | – |
| constant | repeat / before | 1.000 (5) | 0.951 (4) | 1.007 (4) | – |
| delayed | after / before | 1.000 (4) | 1.057 (3) | 1.044 (2) | 1.507 (0) |
| delayed | after / repeat | 1.000 (4) | 1.040 (2) | 1.015 (2) | 1.465 (2) |
| delayed | after / tonic | 1.000 (3) | 0.984 (4) | 1.328 (2) | 2.217 (2) |
| delayed | repeat / before | 1.001 (4) | 1.017 (4) | 0.997 (5) | 0.998 (4) |
| overload | after / before | 0.944 (2) | 0.998 (4) | 1.604 (2) | 2.048 (2) |
| overload | after / repeat | 0.982 (4) | 1.106 (2) | 1.231 (3) | 1.357 (2) |
| overload | after / tonic | 0.966 (2) | 1.172 (2) | 1.810 (2) | 1.934 (2) |
| overload | repeat / before | 0.979 (3) | 0.945 (5) | 1.043 (2) | 1.085 (2) |

## CPU placement

Client CPUs `2,3` then `0,1`. The server uses the other pair.
Median paired after/before ratios over four windows per placement.

| Case | QPS | Server CPU | p99 |
|---|---:|---:|---:|
| empty | 1.106 / 0.894 | 0.991 / 1.046 | 1.013 / 0.994 |
| unary | 0.937 / 0.983 | 0.995 / 1.006 | 0.988 / 1.089 |
| generated | 0.952 / 1.107 | 1.157 / 0.999 | 0.932 / 0.928 |
| tls | 1.041 / 1.142 | 0.944 / 0.894 | 0.897 / 0.918 |
| stream | 1.090 / 0.892 | 0.931 / 1.126 | 0.928 / 1.054 |
| upload | 0.977 / 1.128 | 1.014 / 0.942 | 1.137 / 0.986 |
| ping | 1.015 / 1.009 | 1.017 / 1.047 | 1.014 / 0.878 |
| constant | 1.000 / 0.970 | 1.293 / 0.963 | 0.935 / 4.647 |
| delayed | 1.000 / 1.000 | 1.145 / 0.984 | 1.013 / 1.157 |
| overload | 0.979 / 0.908 | 0.975 / 1.045 | 1.338 / 3.428 |
