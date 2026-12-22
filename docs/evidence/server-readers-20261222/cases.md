# Fixed Tonic client and eight server arms

[Method and decisions](README.md) · [Window summaries](samples.jsonl.gz)

- base `c3d59260d6de9ee91e8f00c3281a6df9464e617e40f73b695ceafaba197a28e7`
- readers `e24f6dbf8eb687763343540f58c998263cd38d297f41d5bba3a438b3e0917d10`
- accept `8d724eeaada1443fec021717b44fcebd0fc093355af9c08a9dcf87fab965f47c`
- trailers `8d32a0db6b958436ef311c232f9e5d7b12204df1855d1ea23d38b362c0387b6d`
- spacing `ef5ca0ae0e10bc3689d9881c356195de6699785f8c2e828513a832a349098a0b`

Dev-loop. Counts sum eight windows. Other values are medians of the eight run
summaries, except worst p99. QPS counts successes through drain, CPU is
process µs per success, RSS is peak server MiB. Latencies in µs include
failed calls and scheduling lag. Drops never started. First is first
response p99, including partial streams. Lag is generator p99.

| Case | Server | Offered | OK | Failed | Drops | QPS | p50 | p99 | Worst p99 | First | Lag | Server CPU | Client CPU | RSS |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| empty | base | 132513 | 132513 | 0 | 0 | 13474 | 69.1 | 138.6 | 241.2 | – | 0.0 | 24.38 | 64.01 | 9.8 |
| empty | readers | 134072 | 134072 | 0 | 0 | 13755 | 69.0 | 135.6 | 248.1 | – | 0.0 | 24.36 | 59.65 | 8.7 |
| empty | accept | 138034 | 138034 | 0 | 0 | 14129 | 68.8 | 137.6 | 222.0 | – | 0.0 | 23.50 | 58.53 | 9.7 |
| empty | tonic | 136132 | 136132 | 0 | 0 | 13637 | 70.4 | 138.3 | 187.7 | – | 0.0 | 26.57 | 60.63 | 7.8 |
| empty | trailers | 141974 | 141974 | 0 | 0 | 13543 | 68.1 | 144.1 | 209.6 | – | 0.0 | 23.20 | 60.26 | 8.6 |
| empty | repeat | 132935 | 132935 | 0 | 0 | 13002 | 72.8 | 140.7 | 147.4 | – | 0.0 | 24.24 | 65.44 | 9.7 |
| empty | spacing | 138442 | 138442 | 0 | 0 | 13936 | 66.2 | 133.7 | 234.6 | – | 0.0 | 24.50 | 58.62 | 8.8 |
| empty | tonic2 | 136187 | 136187 | 0 | 0 | 13477 | 66.8 | 141.1 | 233.8 | – | 0.0 | 28.00 | 57.26 | 7.7 |
| unary | base | 364626 | 364626 | 0 | 0 | 33381 | 232.2 | 465.9 | 525.3 | – | 0.0 | 28.16 | 46.80 | 10.1 |
| unary | readers | 358230 | 358230 | 0 | 0 | 33634 | 228.3 | 453.5 | 513.9 | – | 0.0 | 24.42 | 46.15 | 9.1 |
| unary | accept | 394201 | 394201 | 0 | 0 | 36156 | 208.2 | 396.0 | 471.6 | – | 0.0 | 25.15 | 40.59 | 10.2 |
| unary | tonic | 360489 | 360489 | 0 | 0 | 34747 | 214.5 | 449.4 | 524.6 | – | 0.0 | 34.81 | 39.45 | 8.1 |
| unary | trailers | 353629 | 353629 | 0 | 0 | 33202 | 227.7 | 433.3 | 741.1 | – | 0.0 | 26.39 | 47.84 | 9.0 |
| unary | repeat | 353180 | 353180 | 0 | 0 | 33489 | 221.1 | 435.7 | 516.9 | – | 0.0 | 27.84 | 44.57 | 10.1 |
| unary | spacing | 373853 | 373853 | 0 | 0 | 35392 | 219.3 | 442.5 | 467.1 | – | 0.0 | 25.28 | 44.26 | 9.2 |
| unary | tonic2 | 344781 | 344781 | 0 | 0 | 33005 | 224.4 | 449.4 | 621.1 | – | 0.0 | 33.24 | 45.64 | 8.0 |
| generated | base | 384060 | 384060 | 0 | 0 | 36956 | 199.8 | 436.0 | 493.8 | – | 0.0 | 28.16 | 37.58 | 10.3 |
| generated | readers | 395988 | 395988 | 0 | 0 | 39943 | 180.5 | 444.4 | 519.7 | – | 0.0 | 25.78 | 32.53 | 9.0 |
| generated | accept | 358085 | 358085 | 0 | 0 | 34028 | 213.1 | 420.6 | 562.6 | – | 0.0 | 27.92 | 40.95 | 10.2 |
| generated | tonic | 302875 | 302875 | 0 | 0 | 29787 | 243.9 | 482.4 | 733.5 | – | 0.0 | 40.53 | 49.95 | 8.1 |
| generated | trailers | 341262 | 341262 | 0 | 0 | 33163 | 223.8 | 461.5 | 934.4 | – | 0.0 | 26.34 | 43.66 | 9.1 |
| generated | repeat | 357441 | 357441 | 0 | 0 | 35335 | 200.0 | 426.8 | 828.2 | – | 0.0 | 27.58 | 36.96 | 10.3 |
| generated | spacing | 335952 | 335952 | 0 | 0 | 33787 | 221.5 | 452.7 | 850.4 | – | 0.0 | 29.48 | 44.10 | 9.0 |
| generated | tonic2 | 316582 | 316582 | 0 | 0 | 32456 | 234.1 | 464.6 | 907.5 | – | 0.0 | 31.32 | 47.24 | 8.1 |
| tls | base | 349227 | 349227 | 0 | 0 | 32247 | 234.5 | 469.3 | 587.9 | – | 0.0 | 30.40 | 43.00 | 11.4 |
| tls | readers | 348443 | 348443 | 0 | 0 | 34512 | 212.6 | 452.6 | 842.5 | – | 0.0 | 29.78 | 41.61 | 10.8 |
| tls | accept | 352564 | 352564 | 0 | 0 | 33961 | 228.7 | 446.4 | 521.9 | – | 0.0 | 27.67 | 42.40 | 11.4 |
| tls | tonic | 304067 | 304067 | 0 | 0 | 29961 | 254.8 | 497.8 | 546.3 | – | 0.0 | 41.03 | 50.16 | 9.3 |
| tls | trailers | 340559 | 340559 | 0 | 0 | 33339 | 225.2 | 472.2 | 588.3 | – | 0.0 | 29.91 | 42.06 | 10.5 |
| tls | repeat | 327067 | 327067 | 0 | 0 | 31626 | 238.2 | 476.7 | 565.6 | – | 0.0 | 29.42 | 46.43 | 11.4 |
| tls | spacing | 342073 | 342073 | 0 | 0 | 33380 | 227.0 | 462.2 | 495.6 | – | 0.0 | 27.24 | 44.45 | 10.6 |
| tls | tonic2 | 307482 | 307482 | 0 | 0 | 30769 | 234.2 | 533.8 | 849.7 | – | 0.0 | 38.80 | 44.11 | 9.1 |
| stream | base | 455830 | 455830 | 0 | 0 | 44687 | 706.1 | 1379.2 | 1828.7 | 1368.7 | 0.0 | 25.38 | 34.33 | 10.4 |
| stream | readers | 499265 | 499265 | 0 | 0 | 48442 | 617.0 | 1268.4 | 2070.5 | 1258.1 | 0.0 | 26.31 | 33.18 | 9.5 |
| stream | accept | 443234 | 443234 | 0 | 0 | 39575 | 761.7 | 1453.9 | 2072.7 | 1440.9 | 0.0 | 28.95 | 38.22 | 10.2 |
| stream | tonic | 480441 | 480441 | 0 | 0 | 47012 | 674.1 | 1202.6 | 2584.4 | 1123.8 | 0.0 | 30.22 | 32.51 | 8.7 |
| stream | trailers | 404104 | 404104 | 0 | 0 | 40206 | 769.9 | 1408.8 | 2128.1 | 1397.1 | 0.0 | 29.82 | 39.54 | 9.3 |
| stream | repeat | 388866 | 388866 | 0 | 0 | 39378 | 788.2 | 1497.2 | 3005.8 | 1488.8 | 0.0 | 35.15 | 37.26 | 10.4 |
| stream | spacing | 494220 | 494220 | 0 | 0 | 43586 | 736.1 | 1335.6 | 1530.3 | 1325.3 | 0.0 | 28.65 | 34.46 | 9.6 |
| stream | tonic2 | 477899 | 477899 | 0 | 0 | 43515 | 709.3 | 1263.2 | 1738.2 | 1199.5 | 0.0 | 32.14 | 32.27 | 8.6 |
| upload | base | 309574 | 309574 | 0 | 0 | 30035 | 239.2 | 574.1 | 1320.3 | – | 0.0 | 34.39 | 45.86 | 10.0 |
| upload | readers | 289757 | 289757 | 0 | 0 | 30707 | 230.1 | 610.3 | 1264.3 | – | 0.0 | 33.31 | 44.54 | 9.0 |
| upload | accept | 290298 | 290298 | 0 | 0 | 29565 | 244.6 | 644.3 | 2171.2 | – | 0.0 | 33.17 | 47.26 | 9.9 |
| upload | tonic | 309988 | 309988 | 0 | 0 | 29149 | 232.6 | 526.4 | 3385.7 | – | 0.0 | 40.63 | 46.27 | 8.3 |
| upload | trailers | 308501 | 308501 | 0 | 0 | 28839 | 239.4 | 543.8 | 606.5 | – | 0.0 | 28.01 | 49.83 | 9.0 |
| upload | repeat | 320773 | 320773 | 0 | 0 | 32204 | 224.7 | 507.3 | 694.3 | – | 0.0 | 29.25 | 42.84 | 9.9 |
| upload | spacing | 301005 | 301005 | 0 | 0 | 28216 | 264.5 | 568.5 | 884.7 | – | 0.0 | 31.95 | 51.99 | 9.0 |
| upload | tonic2 | 301666 | 301666 | 0 | 0 | 28450 | 276.2 | 531.2 | 784.9 | – | 0.0 | 33.81 | 51.88 | 8.3 |
| ping | base | 75470 | 75470 | 0 | 0 | 7623 | 1017.1 | 1735.1 | 2481.6 | – | 0.0 | 158.49 | 181.60 | 10.3 |
| ping | readers | 74898 | 74898 | 0 | 0 | 7867 | 977.3 | 1668.2 | 3803.0 | – | 0.0 | 150.51 | 163.41 | 9.4 |
| ping | accept | 68990 | 68990 | 0 | 0 | 7024 | 1087.2 | 1862.6 | 6471.7 | – | 0.0 | 186.30 | 181.66 | 10.4 |
| ping | tonic | 73717 | 73717 | 0 | 0 | 7482 | 1020.3 | 1558.9 | 2150.9 | – | 0.0 | 174.72 | 185.28 | 8.4 |
| ping | trailers | 79115 | 79115 | 0 | 0 | 7715 | 987.4 | 1636.2 | 2891.7 | – | 0.0 | 143.97 | 174.42 | 9.3 |
| ping | repeat | 75995 | 75995 | 0 | 0 | 7777 | 990.4 | 1795.7 | 2662.6 | – | 0.0 | 148.25 | 189.00 | 10.3 |
| ping | spacing | 70736 | 70736 | 0 | 0 | 7105 | 1097.9 | 1801.6 | 3094.7 | – | 0.0 | 187.96 | 183.33 | 9.3 |
| ping | tonic2 | 75870 | 75870 | 0 | 0 | 7632 | 1010.9 | 1532.5 | 6284.4 | – | 0.0 | 165.47 | 188.32 | 8.3 |
| constant | base | 100000 | 99177 | 0 | 823 | 9991 | 967.3 | 1968.2 | 33760.9 | – | 1502.9 | 18.06 | 34.38 | 10.2 |
| constant | readers | 100000 | 99162 | 0 | 838 | 9991 | 984.3 | 1939.3 | 28779.1 | – | 1513.3 | 23.64 | 35.08 | 9.2 |
| constant | accept | 100000 | 97621 | 0 | 2379 | 9982 | 1032.1 | 2956.2 | 36360.8 | – | 1712.5 | 24.40 | 43.43 | 10.3 |
| constant | tonic | 100000 | 99742 | 0 | 258 | 9991 | 1067.6 | 2070.9 | 11843.7 | – | 1573.5 | 27.60 | 40.31 | 8.4 |
| constant | trailers | 100000 | 99144 | 0 | 856 | 9991 | 954.6 | 2182.7 | 20043.1 | – | 1566.1 | 18.80 | 33.23 | 9.2 |
| constant | repeat | 100000 | 96008 | 0 | 3992 | 9645 | 1027.2 | 2373.3 | 58363.9 | – | 2092.4 | 20.24 | 44.62 | 10.2 |
| constant | spacing | 100000 | 98754 | 0 | 1246 | 9990 | 950.6 | 1927.6 | 39579.7 | – | 1541.1 | 18.44 | 33.77 | 9.2 |
| constant | tonic2 | 100000 | 95874 | 0 | 4126 | 9720 | 1028.7 | 2232.0 | 49073.7 | – | 16253.5 | 25.50 | 38.03 | 8.5 |
| delayed | base | 65008 | 64016 | 739 | 253 | 6437 | 11958.3 | 13974.0 | 112260.0 | 2393.6 | 1647.8 | 46.76 | 61.63 | 10.9 |
| delayed | readers | 65008 | 64986 | 0 | 22 | 6437 | 11915.6 | 13458.9 | 80482.6 | 1868.2 | 1462.5 | 44.30 | 55.57 | 10.3 |
| delayed | accept | 65008 | 62151 | 2440 | 417 | 6437 | 11928.5 | 24127.4 | 165274.9 | 2826.2 | 1720.1 | 43.69 | 57.33 | 11.3 |
| delayed | tonic | 65008 | 64582 | 0 | 426 | 6431 | 11904.3 | 36214.3 | 115455.8 | 24486.1 | 1595.4 | 43.13 | 50.78 | 10.0 |
| delayed | trailers | 65008 | 60281 | 3272 | 1455 | 6143 | 11987.4 | 36245.0 | 206735.8 | 3017.4 | 5736.6 | 46.41 | 58.63 | 10.5 |
| delayed | repeat | 65008 | 62576 | 848 | 1584 | 6438 | 11884.9 | 13566.9 | 409601.9 | 2161.3 | 1552.6 | 42.46 | 47.99 | 10.9 |
| delayed | spacing | 65008 | 64470 | 0 | 538 | 6437 | 11883.8 | 13715.7 | 146320.2 | 2243.3 | 1531.8 | 41.23 | 49.95 | 10.2 |
| delayed | tonic2 | 65008 | 64933 | 0 | 75 | 6440 | 11914.1 | 13847.5 | 86463.0 | 2248.4 | 1516.5 | 43.07 | 50.98 | 9.6 |
| overload | base | 250000 | 186900 | 27560 | 35540 | 18722 | 22052.9 | 29451.1 | 102586.0 | 18189.9 | 3077.8 | 37.71 | 46.48 | 13.8 |
| overload | readers | 250000 | 207087 | 0 | 42913 | 20845 | 22419.1 | 26929.7 | 127694.4 | 16218.9 | 1983.1 | 25.86 | 30.24 | 13.0 |
| overload | accept | 250000 | 200730 | 20773 | 28497 | 19812 | 21761.8 | 26544.2 | 35568.8 | 15642.1 | 2140.8 | 29.70 | 35.14 | 14.3 |
| overload | tonic | 250000 | 181723 | 0 | 68277 | 20133 | 23047.3 | 37766.9 | 848884.6 | 23733.0 | 1840.0 | 35.18 | 30.69 | 12.9 |
| overload | trailers | 250000 | 192299 | 19130 | 38571 | 19017 | 22030.5 | 41946.1 | 161178.7 | 17548.8 | 2712.9 | 29.06 | 39.22 | 13.1 |
| overload | repeat | 250000 | 193163 | 19410 | 37427 | 19149 | 22132.1 | 43381.4 | 122354.9 | 24154.9 | 2259.6 | 29.47 | 40.52 | 14.0 |
| overload | spacing | 250000 | 200576 | 0 | 49424 | 19989 | 23018.7 | 40096.4 | 203973.9 | 28771.0 | 2862.1 | 27.37 | 37.46 | 12.9 |
| overload | tonic2 | 250000 | 191718 | 0 | 58282 | 18990 | 24049.4 | 48252.9 | 148418.2 | 37070.4 | 4044.7 | 26.03 | 44.54 | 12.9 |

## Scheduled windows

All offers must succeed and maximum lag must be at most 10% of end-to-end p50.
Check those counts before interpreting latency or throughput ratios.

| Case | Server | No failed RPCs | All offers succeeded | Passed | Worst lag (µs) |
|---|---|---:|---:|---:|---:|
| constant | base | 8 | 6 | 0 | 38589.7 |
| constant | readers | 8 | 6 | 0 | 37169.1 |
| constant | accept | 8 | 4 | 0 | 26227.8 |
| constant | tonic | 8 | 7 | 0 | 11960.3 |
| constant | trailers | 8 | 6 | 0 | 46473.8 |
| constant | repeat | 8 | 3 | 0 | 83784.7 |
| constant | spacing | 8 | 4 | 0 | 46876.5 |
| constant | tonic2 | 8 | 4 | 0 | 73082.4 |
| delayed | base | 7 | 7 | 0 | 44718.8 |
| delayed | readers | 8 | 7 | 0 | 32758.3 |
| delayed | accept | 5 | 5 | 0 | 68035.7 |
| delayed | tonic | 8 | 5 | 0 | 60636.5 |
| delayed | trailers | 2 | 2 | 0 | 139695.5 |
| delayed | repeat | 6 | 6 | 0 | 149180.6 |
| delayed | spacing | 8 | 6 | 0 | 86533.0 |
| delayed | tonic2 | 8 | 7 | 0 | 49157.9 |
| overload | base | 0 | 0 | 0 | 86862.2 |
| overload | readers | 8 | 0 | 0 | 47642.8 |
| overload | accept | 0 | 0 | 0 | 7965.2 |
| overload | tonic | 8 | 0 | 0 | 441960.7 |
| overload | trailers | 0 | 0 | 0 | 50618.0 |
| overload | repeat | 0 | 0 | 0 | 73956.5 |
| overload | spacing | 8 | 0 | 0 | 106065.2 |
| overload | tonic2 | 8 | 0 | 0 | 59191.2 |

## Paired ratios

Median of eight within-block left/right ratios. Parentheses count strictly
higher QPS or lower CPU and p99. The repeat uses the base executable. Tonic2 repeats Tonic.

| Case | Left / right | QPS | Server CPU | p99 | First p99 |
|---|---|---:|---:|---:|---:|
| empty | readers / base | 1.015 (5) | 0.981 (4) | 0.974 (6) | – |
| empty | readers / repeat | 1.013 (4) | 0.997 (4) | 0.995 (5) | – |
| empty | readers / tonic | 1.022 (6) | 0.879 (7) | 0.982 (5) | – |
| empty | accept / base | 0.986 (3) | 0.979 (5) | 0.976 (4) | – |
| empty | accept / repeat | 1.052 (6) | 0.968 (6) | 0.974 (6) | – |
| empty | accept / tonic | 1.015 (4) | 0.891 (7) | 0.979 (4) | – |
| empty | trailers / base | 1.024 (4) | 0.955 (7) | 1.036 (4) | – |
| empty | trailers / repeat | 1.059 (6) | 0.921 (6) | 1.027 (3) | – |
| empty | trailers / tonic | 1.011 (5) | 0.867 (8) | 1.042 (3) | – |
| empty | spacing / base | 1.002 (4) | 1.025 (3) | 0.994 (4) | – |
| empty | spacing / repeat | 1.080 (6) | 1.016 (4) | 0.962 (5) | – |
| empty | spacing / tonic | 1.040 (4) | 0.909 (7) | 0.975 (5) | – |
| empty | spacing / readers | 1.075 (5) | 0.978 (5) | 0.984 (5) | – |
| empty | repeat / base | 0.977 (3) | 0.995 (6) | 0.971 (5) | – |
| empty | tonic2 / tonic | 0.992 (4) | 0.994 (5) | 1.100 (3) | – |
| unary | readers / base | 0.991 (4) | 0.995 (4) | 0.985 (5) | – |
| unary | readers / repeat | 0.979 (3) | 0.881 (5) | 1.052 (3) | – |
| unary | readers / tonic | 0.979 (3) | 0.733 (6) | 0.977 (5) | – |
| unary | accept / base | 1.024 (4) | 0.986 (4) | 0.897 (4) | – |
| unary | accept / repeat | 1.097 (5) | 0.824 (5) | 0.849 (6) | – |
| unary | accept / tonic | 1.091 (5) | 0.728 (8) | 0.916 (5) | – |
| unary | trailers / base | 0.960 (3) | 1.005 (4) | 1.006 (3) | – |
| unary | trailers / repeat | 1.020 (5) | 0.988 (4) | 0.977 (4) | – |
| unary | trailers / tonic | 1.039 (5) | 0.787 (7) | 0.993 (4) | – |
| unary | spacing / base | 1.025 (5) | 0.914 (6) | 0.934 (6) | – |
| unary | spacing / repeat | 1.053 (5) | 0.897 (7) | 0.988 (4) | – |
| unary | spacing / tonic | 1.027 (5) | 0.720 (8) | 0.968 (5) | – |
| unary | spacing / readers | 1.022 (4) | 0.979 (5) | 0.989 (4) | – |
| unary | repeat / base | 0.970 (3) | 0.952 (5) | 0.986 (5) | – |
| unary | tonic2 / tonic | 0.953 (3) | 1.006 (4) | 1.008 (4) | – |
| generated | readers / base | 1.023 (4) | 1.064 (3) | 1.034 (3) | – |
| generated | readers / repeat | 1.122 (6) | 0.902 (6) | 0.951 (4) | – |
| generated | readers / tonic | 1.365 (8) | 0.683 (8) | 0.739 (6) | – |
| generated | accept / base | 0.920 (3) | 1.047 (4) | 1.050 (3) | – |
| generated | accept / repeat | 1.002 (5) | 0.966 (4) | 0.950 (5) | – |
| generated | accept / tonic | 1.180 (7) | 0.691 (8) | 0.858 (7) | – |
| generated | trailers / base | 0.877 (1) | 0.960 (6) | 1.156 (2) | – |
| generated | trailers / repeat | 0.968 (4) | 0.936 (5) | 1.136 (3) | – |
| generated | trailers / tonic | 1.065 (7) | 0.674 (8) | 0.944 (4) | – |
| generated | spacing / base | 0.841 (2) | 1.081 (4) | 1.152 (2) | – |
| generated | spacing / repeat | 0.940 (2) | 0.991 (4) | 1.061 (2) | – |
| generated | spacing / tonic | 1.125 (6) | 0.688 (8) | 0.963 (5) | – |
| generated | spacing / readers | 0.854 (0) | 1.145 (3) | 1.066 (3) | – |
| generated | repeat / base | 0.915 (3) | 1.153 (3) | 1.126 (3) | – |
| generated | tonic2 / tonic | 1.036 (4) | 0.891 (6) | 0.911 (6) | – |
| tls | readers / base | 0.952 (3) | 0.985 (5) | 1.047 (3) | – |
| tls | readers / repeat | 1.031 (5) | 1.011 (4) | 0.984 (5) | – |
| tls | readers / tonic | 1.148 (7) | 0.752 (8) | 0.907 (5) | – |
| tls | accept / base | 1.033 (5) | 1.018 (4) | 0.923 (6) | – |
| tls | accept / repeat | 1.093 (6) | 0.957 (6) | 0.887 (6) | – |
| tls | accept / tonic | 1.134 (6) | 0.656 (8) | 0.986 (7) | – |
| tls | trailers / base | 0.988 (4) | 1.055 (3) | 1.034 (3) | – |
| tls | trailers / repeat | 1.008 (5) | 0.983 (5) | 0.991 (4) | – |
| tls | trailers / tonic | 1.109 (7) | 0.719 (8) | 0.974 (4) | – |
| tls | spacing / base | 0.978 (3) | 1.044 (3) | 1.012 (3) | – |
| tls | spacing / repeat | 1.048 (5) | 0.946 (5) | 0.942 (6) | – |
| tls | spacing / tonic | 1.113 (7) | 0.658 (8) | 0.959 (6) | – |
| tls | spacing / readers | 1.032 (4) | 0.983 (5) | 1.037 (3) | – |
| tls | repeat / base | 0.953 (2) | 1.030 (4) | 1.029 (4) | – |
| tls | tonic2 / tonic | 0.999 (4) | 0.988 (4) | 1.132 (2) | – |
| stream | readers / base | 1.082 (4) | 1.167 (2) | 1.025 (4) | 1.025 (3) |
| stream | readers / repeat | 1.301 (6) | 1.008 (3) | 0.937 (6) | 0.942 (6) |
| stream | readers / tonic | 1.012 (4) | 0.868 (5) | 1.012 (4) | 1.060 (2) |
| stream | accept / base | 0.952 (3) | 1.121 (1) | 1.029 (3) | 1.027 (3) |
| stream | accept / repeat | 1.031 (4) | 1.003 (4) | 0.951 (5) | 0.947 (5) |
| stream | accept / tonic | 0.870 (3) | 1.037 (3) | 1.134 (3) | 1.175 (2) |
| stream | trailers / base | 0.906 (1) | 1.291 (0) | 1.014 (3) | 1.013 (3) |
| stream | trailers / repeat | 1.060 (5) | 0.918 (5) | 0.964 (5) | 0.965 (5) |
| stream | trailers / tonic | 0.855 (1) | 1.030 (3) | 1.138 (2) | 1.192 (2) |
| stream | spacing / base | 1.019 (5) | 1.050 (3) | 0.971 (6) | 0.970 (6) |
| stream | spacing / repeat | 1.198 (6) | 0.882 (6) | 0.884 (7) | 0.882 (7) |
| stream | spacing / tonic | 1.008 (4) | 0.862 (6) | 1.130 (3) | 1.177 (2) |
| stream | spacing / readers | 1.114 (5) | 0.960 (5) | 0.842 (5) | 0.843 (5) |
| stream | repeat / base | 0.906 (1) | 1.310 (2) | 1.126 (2) | 1.118 (2) |
| stream | tonic2 / tonic | 0.972 (3) | 0.936 (4) | 1.022 (4) | 1.039 (3) |
| upload | readers / base | 0.915 (4) | 0.965 (5) | 1.060 (4) | – |
| upload | readers / repeat | 0.899 (2) | 1.060 (4) | 1.214 (2) | – |
| upload | readers / tonic | 0.941 (3) | 0.865 (7) | 1.164 (3) | – |
| upload | accept / base | 0.994 (4) | 0.984 (4) | 0.989 (4) | – |
| upload | accept / repeat | 0.910 (3) | 1.060 (3) | 1.197 (2) | – |
| upload | accept / tonic | 0.965 (4) | 0.821 (7) | 1.098 (3) | – |
| upload | trailers / base | 0.947 (4) | 0.856 (5) | 0.947 (5) | – |
| upload | trailers / repeat | 0.964 (3) | 0.988 (4) | 0.973 (5) | – |
| upload | trailers / tonic | 1.089 (5) | 0.726 (7) | 0.935 (5) | – |
| upload | spacing / base | 0.913 (3) | 0.970 (4) | 0.968 (4) | – |
| upload | spacing / repeat | 0.990 (4) | 1.117 (2) | 0.988 (5) | – |
| upload | spacing / tonic | 0.985 (4) | 0.801 (7) | 0.940 (4) | – |
| upload | spacing / readers | 1.079 (5) | 0.982 (4) | 0.870 (7) | – |
| upload | repeat / base | 1.119 (5) | 0.931 (4) | 0.773 (6) | – |
| upload | tonic2 / tonic | 0.921 (3) | 0.889 (5) | 1.023 (4) | – |
| ping | readers / base | 0.994 (4) | 1.080 (3) | 1.043 (3) | – |
| ping | readers / repeat | 0.977 (3) | 1.043 (4) | 0.992 (4) | – |
| ping | readers / tonic | 1.039 (6) | 0.875 (5) | 1.024 (4) | – |
| ping | accept / base | 0.914 (2) | 1.251 (2) | 1.075 (3) | – |
| ping | accept / repeat | 0.907 (2) | 1.267 (1) | 1.113 (4) | – |
| ping | accept / tonic | 0.916 (2) | 1.043 (1) | 1.262 (2) | – |
| ping | trailers / base | 1.074 (5) | 0.922 (6) | 0.870 (5) | – |
| ping | trailers / repeat | 1.096 (5) | 0.926 (4) | 0.929 (5) | – |
| ping | trailers / tonic | 1.048 (5) | 0.847 (6) | 0.982 (4) | – |
| ping | spacing / base | 0.933 (1) | 1.174 (2) | 1.013 (3) | – |
| ping | spacing / repeat | 0.914 (2) | 1.193 (2) | 0.977 (4) | – |
| ping | spacing / tonic | 0.966 (2) | 1.033 (4) | 1.246 (3) | – |
| ping | spacing / readers | 0.938 (3) | 1.022 (3) | 1.030 (4) | – |
| ping | repeat / base | 1.009 (6) | 0.954 (5) | 1.021 (4) | – |
| ping | tonic2 / tonic | 1.061 (5) | 0.898 (5) | 0.956 (4) | – |
| constant | readers / base | 1.000 (4) | 1.298 (2) | 1.018 (3) | – |
| constant | readers / repeat | 1.018 (4) | 1.143 (2) | 0.884 (5) | – |
| constant | readers / tonic | 1.000 (4) | 0.985 (4) | 0.985 (4) | – |
| constant | accept / base | 0.999 (3) | 1.269 (2) | 1.472 (3) | – |
| constant | accept / repeat | 1.000 (5) | 1.088 (3) | 1.001 (4) | – |
| constant | accept / tonic | 0.999 (3) | 0.830 (6) | 1.425 (3) | – |
| constant | trailers / base | 1.000 (5) | 0.956 (5) | 1.017 (4) | – |
| constant | trailers / repeat | 1.018 (5) | 0.915 (7) | 0.867 (6) | – |
| constant | trailers / tonic | 1.000 (5) | 0.693 (8) | 0.908 (5) | – |
| constant | spacing / base | 1.000 (3) | 1.002 (3) | 1.033 (3) | – |
| constant | spacing / repeat | 1.022 (7) | 0.989 (5) | 0.757 (6) | – |
| constant | spacing / tonic | 0.999 (3) | 0.727 (8) | 0.978 (6) | – |
| constant | spacing / readers | 1.000 (5) | 0.815 (6) | 0.947 (5) | – |
| constant | repeat / base | 0.965 (3) | 1.030 (3) | 1.288 (3) | – |
| constant | tonic2 / tonic | 0.973 (4) | 0.924 (4) | 1.049 (4) | – |
| delayed | readers / base | 1.000 (5) | 0.850 (5) | 0.980 (6) | 0.883 (6) |
| delayed | readers / repeat | 1.000 (3) | 1.077 (3) | 0.992 (4) | 0.865 (5) |
| delayed | readers / tonic | 1.001 (5) | 1.016 (3) | 0.917 (5) | 0.872 (5) |
| delayed | accept / base | 1.000 (2) | 0.978 (4) | 1.472 (3) | 1.118 (4) |
| delayed | accept / repeat | 1.000 (4) | 1.008 (4) | 1.070 (2) | 1.055 (4) |
| delayed | accept / tonic | 1.000 (2) | 0.999 (4) | 0.988 (5) | 0.900 (5) |
| delayed | trailers / base | 0.962 (2) | 0.896 (5) | 2.067 (2) | 1.023 (4) |
| delayed | trailers / repeat | 0.972 (2) | 1.160 (2) | 1.854 (1) | 1.097 (3) |
| delayed | trailers / tonic | 0.955 (1) | 1.095 (1) | 1.938 (3) | 0.948 (4) |
| delayed | spacing / base | 1.000 (4) | 0.846 (5) | 0.985 (6) | 0.867 (5) |
| delayed | spacing / repeat | 1.000 (2) | 0.960 (5) | 1.007 (4) | 1.023 (4) |
| delayed | spacing / tonic | 1.001 (4) | 0.927 (7) | 0.629 (4) | 0.545 (4) |
| delayed | spacing / readers | 1.000 (4) | 0.870 (6) | 0.994 (4) | 0.933 (5) |
| delayed | repeat / base | 1.000 (5) | 0.882 (4) | 0.978 (5) | 0.923 (5) |
| delayed | tonic2 / tonic | 1.002 (5) | 0.989 (4) | 0.618 (4) | 0.555 (4) |
| overload | readers / base | 1.089 (8) | 0.813 (7) | 0.971 (5) | 1.104 (3) |
| overload | readers / repeat | 1.085 (7) | 0.854 (6) | 0.730 (7) | 0.669 (6) |
| overload | readers / tonic | 1.044 (6) | 0.768 (7) | 0.754 (6) | 0.703 (6) |
| overload | accept / base | 1.028 (6) | 0.896 (6) | 0.903 (6) | 0.932 (5) |
| overload | accept / repeat | 1.042 (7) | 0.916 (5) | 0.612 (6) | 0.625 (7) |
| overload | accept / tonic | 1.024 (6) | 0.904 (4) | 0.747 (8) | 0.698 (8) |
| overload | trailers / base | 1.010 (5) | 0.802 (6) | 1.423 (2) | 1.103 (3) |
| overload | trailers / repeat | 1.005 (5) | 1.009 (4) | 1.032 (3) | 0.944 (5) |
| overload | trailers / tonic | 1.028 (5) | 0.830 (5) | 0.804 (6) | 0.771 (8) |
| overload | spacing / base | 1.008 (5) | 0.878 (6) | 1.496 (3) | 1.772 (3) |
| overload | spacing / repeat | 1.016 (7) | 0.932 (5) | 1.126 (2) | 1.209 (1) |
| overload | spacing / tonic | 1.024 (6) | 0.827 (6) | 1.009 (4) | 1.060 (3) |
| overload | spacing / readers | 0.960 (2) | 1.069 (3) | 1.498 (3) | 1.814 (3) |
| overload | repeat / base | 0.996 (3) | 0.954 (4) | 1.324 (2) | 1.479 (3) |
| overload | tonic2 / tonic | 0.948 (3) | 0.753 (8) | 0.966 (4) | 1.017 (4) |

## Dispatch failures

- delayed accept × 451 `code: 'Some resource has been exhausted', message: "h2 protocol error: http2 error", source: tonic::transport::Error(Transport, hyper::Error(Http2, Error { kind: GoAway(b"too_many_data_frames", ENHANCE_YOUR_CALM, Remote) }))`
- delayed accept × 684 `code: 'The operation was cancelled', message: "operation was canceled", source: tonic::transport::Error(Transport, hyper::Error(Canceled, "connection closed"))`
- delayed accept × 264 `code: 'Unknown error', message: "h2 protocol error: error reading a body from connection", source: hyper::Error(Body, Error { kind: Io(Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }) })`
- delayed accept × 1037 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(Io, Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }))`
- delayed accept × 4 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(User(DispatchGone), "runtime dropped the dispatch task"))`
- delayed base × 10 `code: 'Some resource has been exhausted', message: "h2 protocol error: http2 error", source: tonic::transport::Error(Transport, hyper::Error(Http2, Error { kind: GoAway(b"too_many_data_frames", ENHANCE_YOUR_CALM, Remote) }))`
- delayed base × 254 `code: 'The operation was cancelled', message: "operation was canceled", source: tonic::transport::Error(Transport, hyper::Error(Canceled, "connection closed"))`
- delayed base × 48 `code: 'Unknown error', message: "h2 protocol error: error reading a body from connection", source: hyper::Error(Body, Error { kind: Io(Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }) })`
- delayed base × 426 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(Io, Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }))`
- delayed base × 1 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(User(DispatchGone), "runtime dropped the dispatch task"))`
- delayed repeat × 192 `code: 'Some resource has been exhausted', message: "h2 protocol error: http2 error", source: tonic::transport::Error(Transport, hyper::Error(Http2, Error { kind: GoAway(b"too_many_data_frames", ENHANCE_YOUR_CALM, Remote) }))`
- delayed repeat × 148 `code: 'The operation was cancelled', message: "operation was canceled", source: tonic::transport::Error(Transport, hyper::Error(Canceled, "connection closed"))`
- delayed repeat × 60 `code: 'Unknown error', message: "h2 protocol error: error reading a body from connection", source: hyper::Error(Body, Error { kind: Io(Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }) })`
- delayed repeat × 448 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(Io, Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }))`
- delayed trailers × 516 `code: 'Some resource has been exhausted', message: "h2 protocol error: http2 error", source: tonic::transport::Error(Transport, hyper::Error(Http2, Error { kind: GoAway(b"too_many_data_frames", ENHANCE_YOUR_CALM, Remote) }))`
- delayed trailers × 755 `code: 'The operation was cancelled', message: "operation was canceled", source: tonic::transport::Error(Transport, hyper::Error(Canceled, "connection closed"))`
- delayed trailers × 532 `code: 'Unknown error', message: "h2 protocol error: error reading a body from connection", source: hyper::Error(Body, Error { kind: Io(Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }) })`
- delayed trailers × 1462 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(Io, Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }))`
- delayed trailers × 7 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(User(DispatchGone), "runtime dropped the dispatch task"))`
- overload accept × 2159 `code: 'Some resource has been exhausted', message: "h2 protocol error: http2 error", source: tonic::transport::Error(Transport, hyper::Error(Http2, Error { kind: GoAway(b"too_many_data_frames", ENHANCE_YOUR_CALM, Remote) }))`
- overload accept × 4825 `code: 'The operation was cancelled', message: "operation was canceled", source: tonic::transport::Error(Transport, hyper::Error(Canceled, "connection closed"))`
- overload accept × 5729 `code: 'Unknown error', message: "h2 protocol error: error reading a body from connection", source: hyper::Error(Body, Error { kind: Io(Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }) })`
- overload accept × 8015 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(Io, Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }))`
- overload accept × 45 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(User(DispatchGone), "runtime dropped the dispatch task"))`
- overload base × 3062 `code: 'Some resource has been exhausted', message: "h2 protocol error: http2 error", source: tonic::transport::Error(Transport, hyper::Error(Http2, Error { kind: GoAway(b"too_many_data_frames", ENHANCE_YOUR_CALM, Remote) }))`
- overload base × 6867 `code: 'The operation was cancelled', message: "operation was canceled", source: tonic::transport::Error(Transport, hyper::Error(Canceled, "connection closed"))`
- overload base × 6705 `code: 'Unknown error', message: "h2 protocol error: error reading a body from connection", source: hyper::Error(Body, Error { kind: Io(Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }) })`
- overload base × 1 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(Io, Custom { kind: BrokenPipe, error: "connection closed because of a broken pipe" }))`
- overload base × 10868 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(Io, Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }))`
- overload base × 57 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(User(DispatchGone), "runtime dropped the dispatch task"))`
- overload repeat × 1979 `code: 'Some resource has been exhausted', message: "h2 protocol error: http2 error", source: tonic::transport::Error(Transport, hyper::Error(Http2, Error { kind: GoAway(b"too_many_data_frames", ENHANCE_YOUR_CALM, Remote) }))`
- overload repeat × 4990 `code: 'The operation was cancelled', message: "operation was canceled", source: tonic::transport::Error(Transport, hyper::Error(Canceled, "connection closed"))`
- overload repeat × 5203 `code: 'Unknown error', message: "h2 protocol error: error reading a body from connection", source: hyper::Error(Body, Error { kind: Io(Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }) })`
- overload repeat × 1 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(Io, Custom { kind: BrokenPipe, error: "connection closed because of a broken pipe" }))`
- overload repeat × 7200 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(Io, Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }))`
- overload repeat × 37 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(User(DispatchGone), "runtime dropped the dispatch task"))`
- overload trailers × 1838 `code: 'Some resource has been exhausted', message: "h2 protocol error: http2 error", source: tonic::transport::Error(Transport, hyper::Error(Http2, Error { kind: GoAway(b"too_many_data_frames", ENHANCE_YOUR_CALM, Remote) }))`
- overload trailers × 5376 `code: 'The operation was cancelled', message: "operation was canceled", source: tonic::transport::Error(Transport, hyper::Error(Canceled, "connection closed"))`
- overload trailers × 4851 `code: 'Unknown error', message: "h2 protocol error: error reading a body from connection", source: hyper::Error(Body, Error { kind: Io(Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }) })`
- overload trailers × 7024 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(Io, Custom { kind: BrokenPipe, error: "stream closed because of a broken pipe" }))`
- overload trailers × 41 `code: 'Unknown error', message: "transport error", source: tonic::transport::Error(Transport, hyper::Error(User(DispatchGone), "runtime dropped the dispatch task"))`
