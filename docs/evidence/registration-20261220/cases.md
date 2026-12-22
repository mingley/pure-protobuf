# Client response registration with a fixed Tonic server

Local dev-loop measurements. [Method and limits](README.md).

Binary SHA-256 for both controls and Tonic, then for the candidate.

- `12233928190fcacc156e4f71821941c4172bc2ddc5adee318f7813e35fa9387b`
- `b0bf5404e97edc1a18799d91153a5a91dcbfc3fbd1ac0c8a7836ce4b92259984`

Eight 1.25 s windows per cell. Totals include all eight windows. Other columns
show medians of run summaries, plus the highest observed run p99. Latencies
are in µs from the scheduled arrival. First is first response p99. CPU is
process µs per success. RSS is peak server MiB. QPS includes drain time.
Drops are client admission overflows. Latencies include failed dispatches.

| Case | Client | Offered | OK | Failed | Drops | QPS | p50 | p99 | Worst p99 | First | Lag p99 | Client CPU | Server CPU | RSS |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| empty | before | 260016 | 260016 | 0 | 0 | 24775 | 39.5 | 82.4 | 122.8 | – | 0.0 | 17.45 | 20.43 | 7.1 |
| empty | after | 255415 | 255415 | 0 | 0 | 24901 | 35.9 | 83.7 | 130.7 | – | 0.0 | 17.69 | 21.09 | 7.0 |
| empty | repeat | 257436 | 257436 | 0 | 0 | 24626 | 35.2 | 87.5 | 128.8 | – | 0.0 | 17.73 | 20.61 | 7.0 |
| empty | tonic | 146233 | 146233 | 0 | 0 | 14181 | 65.9 | 140.1 | 208.7 | – | 0.0 | 54.75 | 26.86 | 7.1 |
| unary | before | 478315 | 478315 | 0 | 0 | 44165 | 172.1 | 354.0 | 398.2 | – | 0.0 | 24.76 | 26.86 | 7.5 |
| unary | after | 504862 | 504862 | 0 | 0 | 48921 | 148.7 | 368.0 | 430.6 | – | 0.0 | 25.36 | 24.92 | 7.5 |
| unary | repeat | 481477 | 481477 | 0 | 0 | 44782 | 165.5 | 335.2 | 651.3 | – | 0.0 | 28.03 | 28.70 | 7.4 |
| unary | tonic | 355497 | 355497 | 0 | 0 | 31780 | 238.9 | 444.1 | 796.9 | – | 0.0 | 49.60 | 36.74 | 7.5 |
| generated | before | 480494 | 480494 | 0 | 0 | 44577 | 167.8 | 360.5 | 492.4 | – | 0.0 | 27.44 | 25.34 | 7.5 |
| generated | after | 507335 | 507335 | 0 | 0 | 50770 | 145.2 | 328.0 | 387.4 | – | 0.0 | 23.78 | 24.53 | 7.4 |
| generated | repeat | 493436 | 493436 | 0 | 0 | 43967 | 166.8 | 364.1 | 440.8 | – | 0.0 | 28.81 | 26.72 | 7.4 |
| generated | tonic | 383365 | 383365 | 0 | 0 | 34168 | 229.2 | 399.8 | 524.4 | – | 0.0 | 46.01 | 34.50 | 7.6 |
| tls | before | 436127 | 436127 | 0 | 0 | 41509 | 186.5 | 385.1 | 889.3 | – | 0.0 | 27.06 | 26.24 | 9.1 |
| tls | after | 447992 | 447992 | 0 | 0 | 40249 | 189.4 | 392.9 | 416.0 | – | 0.0 | 30.46 | 29.77 | 9.0 |
| tls | repeat | 452545 | 452545 | 0 | 0 | 40887 | 182.4 | 373.3 | 525.8 | – | 0.0 | 29.29 | 29.93 | 9.1 |
| tls | tonic | 334667 | 334667 | 0 | 0 | 29810 | 248.3 | 505.6 | 907.4 | – | 0.0 | 48.11 | 40.70 | 9.2 |
| stream | before | 650943 | 650943 | 0 | 0 | 53897 | 605.2 | 1086.9 | 1347.0 | 1019.9 | 0.0 | 23.56 | 22.59 | 8.1 |
| stream | after | 683033 | 683033 | 0 | 0 | 62433 | 474.0 | 1131.3 | 1159.7 | 1048.5 | 0.0 | 20.46 | 21.79 | 8.0 |
| stream | repeat | 646545 | 646545 | 0 | 0 | 55312 | 551.1 | 1069.8 | 1212.6 | 1003.7 | 0.0 | 23.59 | 22.04 | 8.1 |
| stream | tonic | 611491 | 611491 | 0 | 0 | 46206 | 679.4 | 1161.2 | 1547.8 | 1094.6 | 0.0 | 26.66 | 27.92 | 8.3 |
| upload | before | 443233 | 443233 | 0 | 0 | 40656 | 180.1 | 386.8 | 1275.2 | – | 0.0 | 28.60 | 29.60 | 7.6 |
| upload | after | 492404 | 492404 | 0 | 0 | 47255 | 156.3 | 356.7 | 397.5 | – | 0.0 | 26.04 | 21.56 | 7.6 |
| upload | repeat | 499387 | 499387 | 0 | 0 | 47152 | 148.8 | 356.2 | 383.1 | – | 0.0 | 24.98 | 22.35 | 7.6 |
| upload | tonic | 349892 | 349892 | 0 | 0 | 34983 | 180.9 | 548.4 | 1324.8 | – | 0.0 | 40.32 | 31.14 | 7.8 |
| ping | before | 90586 | 90586 | 0 | 0 | 8473 | 892.6 | 1850.9 | 4517.4 | – | 0.0 | 127.35 | 153.63 | 8.0 |
| ping | after | 91011 | 91011 | 0 | 0 | 8208 | 954.7 | 1536.1 | 2694.7 | – | 0.0 | 132.28 | 155.21 | 7.8 |
| ping | repeat | 89244 | 89244 | 0 | 0 | 8163 | 949.6 | 1546.9 | 2687.1 | – | 0.0 | 139.88 | 173.56 | 7.8 |
| ping | tonic | 78919 | 78919 | 0 | 0 | 7704 | 996.8 | 1797.6 | 6956.3 | – | 0.0 | 163.22 | 165.32 | 8.0 |
| constant | before | 100000 | 99136 | 0 | 864 | 9995 | 934.4 | 1772.8 | 9234.2 | – | 1455.0 | 27.50 | 23.20 | 7.7 |
| constant | after | 100000 | 99658 | 0 | 342 | 9994 | 939.7 | 1968.7 | 2994.4 | – | 1479.9 | 28.07 | 22.80 | 7.6 |
| constant | repeat | 100000 | 98594 | 0 | 1406 | 9991 | 941.1 | 1850.8 | 18502.3 | – | 1519.5 | 27.17 | 21.60 | 7.6 |
| constant | tonic | 100000 | 98538 | 0 | 1462 | 9895 | 1064.2 | 2208.9 | 21647.0 | – | 1695.1 | 44.60 | 26.49 | 7.8 |
| delayed | before | 65008 | 65008 | 0 | 0 | 6439 | 11808.7 | 13442.4 | 60030.6 | 1799.0 | 1430.9 | 36.17 | 40.00 | 9.0 |
| delayed | after | 65008 | 64947 | 0 | 61 | 6439 | 11883.4 | 14306.0 | 82665.7 | 2782.1 | 1709.5 | 39.50 | 40.61 | 9.5 |
| delayed | repeat | 65008 | 64891 | 0 | 117 | 6440 | 11840.1 | 13856.5 | 88152.6 | 2497.8 | 1498.2 | 36.12 | 43.07 | 9.4 |
| delayed | tonic | 65008 | 65008 | 0 | 0 | 6437 | 11867.8 | 13386.7 | 43817.6 | 1701.0 | 1398.2 | 41.85 | 41.23 | 9.0 |
| overload | before | 250000 | 206210 | 0 | 43790 | 20415 | 20211.3 | 62023.0 | 72436.3 | 49782.4 | 1942.4 | 30.25 | 28.00 | 12.4 |
| overload | after | 250000 | 210880 | 0 | 39120 | 20808 | 20072.6 | 53196.9 | 60205.7 | 41978.8 | 1791.1 | 25.95 | 22.10 | 12.4 |
| overload | repeat | 250000 | 214488 | 0 | 35512 | 21184 | 19689.4 | 53637.2 | 58386.7 | 42361.4 | 1745.1 | 24.18 | 22.65 | 12.8 |
| overload | tonic | 250000 | 198735 | 0 | 51265 | 19676 | 23160.2 | 30561.3 | 73889.2 | 19209.3 | 2097.2 | 32.21 | 28.94 | 12.8 |

## Scheduled windows

A window passes this screen if every offer succeeds and maximum lag
is at most 10% of its end-to-end p50. Counts include all eight windows.

| Case | Client | All offers succeeded | Passed | Worst lag (µs) |
|---|---|---:|---:|---:|
| constant | before | 6 | 0 | 63460.9 |
| constant | after | 6 | 0 | 3145.1 |
| constant | repeat | 5 | 0 | 33135.3 |
| constant | tonic | 3 | 0 | 29761.0 |
| delayed | before | 8 | 0 | 4234.7 |
| delayed | after | 7 | 0 | 43868.1 |
| delayed | repeat | 7 | 0 | 13574.2 |
| delayed | tonic | 8 | 0 | 16254.7 |
| overload | before | 0 | 0 | 35870.8 |
| overload | after | 0 | 0 | 27275.9 |
| overload | repeat | 0 | 0 | 33506.2 |
| overload | tonic | 0 | 0 | 38901.4 |

## Paired ratios

Each cell gives the median left/right ratio and the count of strictly better
windows for the left side out of eight. Higher QPS and lower CPU and p99 help.
The final pair runs identical code. Scheduled QPS can be limited by the offer
rate. Check drops and lag alongside latency.

| Case | Left / right | QPS | Client CPU | p99 | First p99 |
|---|---|---:|---:|---:|---:|
| empty | after / before | 0.994 (4) | 1.012 (3) | 1.047 (2) | – |
| empty | after / repeat | 0.992 (4) | 1.045 (2) | 0.958 (6) | – |
| empty | after / tonic | 1.751 (8) | 0.314 (8) | 0.582 (8) | – |
| empty | repeat / before | 0.982 (3) | 0.996 (4) | 1.093 (1) | – |
| unary | after / before | 1.014 (5) | 1.067 (2) | 1.080 (1) | – |
| unary | after / repeat | 1.087 (6) | 0.953 (6) | 1.006 (4) | – |
| unary | after / tonic | 1.419 (8) | 0.577 (8) | 0.815 (8) | – |
| unary | repeat / before | 1.068 (5) | 1.070 (4) | 1.041 (4) | – |
| generated | after / before | 0.992 (3) | 0.981 (5) | 0.905 (6) | – |
| generated | after / repeat | 1.013 (4) | 0.971 (6) | 0.969 (4) | – |
| generated | after / tonic | 1.274 (8) | 0.610 (8) | 0.862 (8) | – |
| generated | repeat / before | 1.026 (4) | 0.954 (6) | 0.973 (5) | – |
| tls | after / before | 0.967 (3) | 0.951 (5) | 0.950 (5) | – |
| tls | after / repeat | 0.977 (2) | 0.989 (4) | 1.056 (3) | – |
| tls | after / tonic | 1.317 (8) | 0.609 (8) | 0.768 (7) | – |
| tls | repeat / before | 1.003 (4) | 1.006 (4) | 0.946 (5) | – |
| stream | after / before | 1.029 (5) | 0.978 (6) | 0.991 (4) | 0.982 (5) |
| stream | after / repeat | 1.008 (4) | 0.980 (5) | 0.975 (5) | 0.983 (4) |
| stream | after / tonic | 1.061 (6) | 0.790 (6) | 0.939 (6) | 0.920 (6) |
| stream | repeat / before | 0.997 (3) | 1.016 (3) | 1.017 (3) | 1.023 (3) |
| upload | after / before | 0.957 (3) | 1.029 (4) | 0.936 (5) | – |
| upload | after / repeat | 0.930 (3) | 1.030 (4) | 1.051 (3) | – |
| upload | after / tonic | 1.381 (7) | 0.675 (7) | 0.717 (8) | – |
| upload | repeat / before | 1.028 (4) | 0.990 (5) | 0.923 (5) | – |
| ping | after / before | 0.980 (4) | 1.015 (4) | 0.963 (5) | – |
| ping | after / repeat | 1.002 (4) | 0.909 (7) | 0.910 (6) | – |
| ping | after / tonic | 1.170 (6) | 0.780 (7) | 0.796 (6) | – |
| ping | repeat / before | 0.982 (2) | 1.064 (3) | 1.004 (4) | – |
| constant | after / before | 1.000 (4) | 0.940 (6) | 0.993 (5) | – |
| constant | after / repeat | 1.000 (4) | 1.012 (4) | 1.072 (2) | – |
| constant | after / tonic | 1.001 (5) | 0.665 (8) | 0.846 (7) | – |
| constant | repeat / before | 1.000 (3) | 0.955 (6) | 1.022 (4) | – |
| delayed | after / before | 1.000 (2) | 1.087 (2) | 1.055 (2) | 1.345 (2) |
| delayed | after / repeat | 1.000 (5) | 0.942 (5) | 1.014 (3) | 1.056 (3) |
| delayed | after / tonic | 1.000 (5) | 0.847 (7) | 1.021 (2) | 1.193 (3) |
| delayed | repeat / before | 1.000 (4) | 1.077 (2) | 1.033 (2) | 1.203 (3) |
| overload | after / before | 1.001 (4) | 0.909 (5) | 0.929 (7) | 0.903 (7) |
| overload | after / repeat | 0.984 (2) | 0.980 (4) | 1.000 (4) | 0.974 (5) |
| overload | after / tonic | 1.058 (7) | 0.783 (7) | 1.830 (3) | 2.353 (3) |
| overload | repeat / before | 1.031 (7) | 0.868 (5) | 0.895 (6) | 0.888 (6) |

## CPU placement

Client CPUs `2,3` then `0,1`. The server uses the other pair.
Median paired after/before ratios over four windows per placement.

| Case | QPS | Client CPU | p99 |
|---|---:|---:|---:|
| empty | 1.047 / 0.961 | 0.971 / 1.023 | 1.095 / 0.948 |
| unary | 1.120 / 0.963 | 1.061 / 1.085 | 1.048 / 1.107 |
| generated | 1.106 / 0.956 | 1.003 / 0.976 | 0.867 / 0.909 |
| tls | 1.100 / 0.952 | 0.951 / 1.018 | 0.848 / 1.062 |
| stream | 1.099 / 0.986 | 0.959 / 0.988 | 0.923 / 0.997 |
| upload | 1.121 / 0.957 | 0.979 / 1.045 | 0.854 / 1.008 |
| ping | 0.907 / 1.022 | 1.077 / 0.922 | 1.164 / 0.937 |
| constant | 1.000 / 1.000 | 0.935 / 0.940 | 0.993 / 1.087 |
| delayed | 1.000 / 1.000 | 1.087 / 1.112 | 1.037 / 1.209 |
| overload | 1.036 / 0.994 | 0.874 / 0.909 | 0.870 / 0.943 |
