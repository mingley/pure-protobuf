# DATA budget comparison

One release binary for both peers. SHA-256 `add397cd76fcf3c92e298e942f4e90c3dbd80f6ebca2dd7c7841b072e169ee18`.

Each row covers six windows. Counts are totals. QPS counts successes including drain time.
CPU is server µs per success, including warmup, failed work and drain.
RSS is server high-water MiB. Latencies are µs.
Time, rate and memory columns are medians except worst scheduling lag.
p50 and p99 include failed completions and exclude pre-dispatch drops.
First is first valid reply p99, including calls that fail later.
Pass counts windows with full delivery and
maximum scheduling lag at most a tenth of median end-to-end latency.

Named is the subset of failures that explicitly say `too_many_data_frames`. Other errors can include a closed connection. Raw summaries retain the error strings.

## stream with tonic client

| Server | Offered | OK | Failed | Named | Dropped | QPS | CPU | RSS | p50 | p99 | First | Lag p99 | Worst lag | Pass |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| base | 303724 | 303724 | 0 | 0 | 0 | 39675.4 | 29.2 | 9.3 | 765.9 | 1408.6 | 1399.9 | 0.0 | 0.0 | 6 |
| matched | 343469 | 343469 | 0 | 0 | 0 | 42371.5 | 30.4 | 9.4 | 778.2 | 1308.0 | 1298.0 | 0.0 | 0.0 | 6 |
| tonic | 338679 | 338679 | 0 | 0 | 0 | 44141.4 | 31.3 | 7.7 | 715.5 | 1228.5 | 1167.1 | 0.0 | 0.0 | 6 |
| limit | 343782 | 343782 | 0 | 0 | 0 | 40437.5 | 28.3 | 9.3 | 770.2 | 1270.2 | 1259.2 | 0.0 | 0.0 | 6 |
| repeat | 362911 | 362911 | 0 | 0 | 0 | 41696.3 | 30.0 | 9.3 | 764.7 | 1267.0 | 1258.3 | 0.0 | 0.0 | 6 |
| tonic2 | 304864 | 304864 | 0 | 0 | 0 | 41029.3 | 32.1 | 7.8 | 747.2 | 1317.0 | 1255.9 | 0.0 | 0.0 | 6 |

Median paired QPS ratio and count of faster windows out of six. Ratios include incomplete delivery.

| Server | / base | / repeat | / tonic | / tonic2 |
|---|---:|---:|---:|---:|
| base | – | 0.921 (2) | 0.885 (1) | 0.994 (3) |
| repeat | 1.088 (4) | – | 0.941 (2) | 1.040 (4) |
| limit | 1.054 (4) | 0.990 (2) | 0.928 (2) | 1.009 (3) |
| matched | 1.110 (5) | 1.005 (4) | 0.962 (3) | 1.064 (3) |
| tonic2 | 1.006 (3) | 0.962 (2) | 0.905 (0) | – |

## constant with tonic client

| Server | Offered | OK | Failed | Named | Dropped | QPS | CPU | RSS | p50 | p99 | First | Lag p99 | Worst lag | Pass |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| base | 75000 | 73857 | 0 | 0 | 1143 | 9990.2 | 19.3 | 9.1 | 980.1 | 2066.8 | – | 1576.9 | 75691.6 | 0 |
| matched | 75000 | 73162 | 0 | 0 | 1838 | 9991.4 | 20.0 | 9.1 | 983.2 | 2120.1 | – | 1598.7 | 51000.6 | 0 |
| tonic | 75000 | 73863 | 0 | 0 | 1137 | 9991.6 | 26.0 | 7.3 | 1017.6 | 2053.6 | – | 1539.8 | 69418.2 | 0 |
| limit | 75000 | 74185 | 0 | 0 | 815 | 9995.8 | 20.0 | 9.0 | 961.1 | 1942.9 | – | 1516.0 | 80701.9 | 0 |
| repeat | 75000 | 73268 | 0 | 0 | 1732 | 9989.5 | 18.7 | 9.2 | 986.8 | 2191.4 | – | 1596.9 | 51665.4 | 0 |
| tonic2 | 75000 | 74366 | 0 | 0 | 634 | 9993.7 | 29.2 | 7.2 | 1085.8 | 2194.5 | – | 1682.5 | 69547.4 | 0 |

Median paired QPS ratio and count of faster windows out of six. Ratios include incomplete delivery.

| Server | / base | / repeat | / tonic | / tonic2 |
|---|---:|---:|---:|---:|
| base | – | 1.000 (3) | 1.000 (4) | 1.000 (2) |
| repeat | 1.000 (3) | – | 1.000 (3) | 1.000 (3) |
| limit | 1.000 (4) | 1.001 (4) | 1.000 (5) | 1.000 (3) |
| matched | 1.000 (2) | 1.000 (3) | 1.000 (4) | 1.000 (3) |
| tonic2 | 1.000 (4) | 1.000 (3) | 1.000 (5) | – |

## delayed with tonic client

| Server | Offered | OK | Failed | Named | Dropped | QPS | CPU | RSS | p50 | p99 | First | Lag p99 | Worst lag | Pass |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| base | 48756 | 47983 | 773 | 92 | 0 | 6436.8 | 36.9 | 10.0 | 11826.9 | 13352.9 | 1815.4 | 1414.8 | 66385.8 | 0 |
| matched | 48756 | 47603 | 0 | 0 | 1153 | 6367.5 | 40.1 | 10.7 | 11906.8 | 55399.3 | 44918.8 | 23676.9 | 119197.8 | 0 |
| tonic | 48756 | 48449 | 0 | 0 | 307 | 6437.6 | 38.6 | 8.5 | 11922.8 | 13522.0 | 1881.5 | 1510.9 | 75821.8 | 0 |
| limit | 48756 | 48359 | 0 | 0 | 397 | 6438.3 | 38.5 | 10.1 | 11894.9 | 13631.4 | 2098.8 | 1538.4 | 70446.2 | 0 |
| repeat | 48756 | 47721 | 845 | 168 | 190 | 6439.4 | 37.2 | 10.1 | 11888.4 | 15843.2 | 1974.9 | 1516.8 | 109318.5 | 0 |
| tonic2 | 48756 | 47942 | 0 | 0 | 814 | 6437.7 | 40.6 | 8.5 | 11982.7 | 13536.9 | 1850.8 | 1500.2 | 124983.1 | 0 |

Median paired QPS ratio and count of faster windows out of six. Ratios include incomplete delivery.

| Server | / base | / repeat | / tonic | / tonic2 |
|---|---:|---:|---:|---:|
| base | – | 1.000 (2) | 1.000 (3) | 1.000 (2) |
| repeat | 1.000 (4) | – | 1.000 (3) | 1.000 (5) |
| limit | 1.000 (3) | 1.000 (3) | 1.000 (4) | 1.000 (4) |
| matched | 1.000 (3) | 0.989 (3) | 0.996 (1) | 0.989 (2) |
| tonic2 | 1.000 (4) | 1.000 (1) | 1.000 (3) | – |

## overload with tonic client

| Server | Offered | OK | Failed | Named | Dropped | QPS | CPU | RSS | p50 | p99 | First | Lag p99 | Worst lag | Pass |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| base | 187500 | 146722 | 13477 | 1747 | 27301 | 19399.8 | 29.5 | 13.2 | 22203.7 | 28189.0 | 17875.7 | 2151.3 | 113079.8 | 0 |
| matched | 187500 | 148624 | 0 | 0 | 38876 | 19698.4 | 29.5 | 12.9 | 23725.6 | 52651.9 | 39800.4 | 1994.4 | 97154.5 | 0 |
| tonic | 187500 | 145871 | 0 | 0 | 41629 | 19360.7 | 32.5 | 11.8 | 24412.9 | 48684.4 | 36373.0 | 5767.5 | 79699.2 | 0 |
| limit | 187500 | 150751 | 0 | 0 | 36749 | 20190.4 | 24.9 | 12.6 | 22570.8 | 64623.0 | 49925.7 | 17396.0 | 76733.0 | 0 |
| repeat | 187500 | 147906 | 11426 | 1023 | 28168 | 19975.0 | 32.0 | 13.0 | 22287.9 | 45247.3 | 17502.8 | 2156.5 | 73537.2 | 0 |
| tonic2 | 187500 | 151708 | 0 | 0 | 35792 | 20003.1 | 22.8 | 12.2 | 23150.4 | 28957.7 | 17908.6 | 2031.3 | 5055.2 | 0 |

Median paired QPS ratio and count of faster windows out of six. Ratios include incomplete delivery.

| Server | / base | / repeat | / tonic | / tonic2 |
|---|---:|---:|---:|---:|
| base | – | 0.982 (1) | 0.997 (3) | 0.956 (1) |
| repeat | 1.019 (5) | – | 1.025 (5) | 0.977 (2) |
| limit | 1.023 (3) | 1.029 (4) | 1.056 (4) | 0.976 (3) |
| matched | 1.012 (5) | 0.984 (2) | 1.014 (3) | 0.973 (1) |
| tonic2 | 1.046 (5) | 1.024 (4) | 1.047 (4) | – |

## delayed with native client

| Server | Offered | OK | Failed | Named | Dropped | QPS | CPU | RSS | p50 | p99 | First | Lag p99 | Worst lag | Pass |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| base | 48756 | 48159 | 0 | 0 | 597 | 6427.7 | 35.1 | 11.6 | 11890.5 | 73744.7 | 56034.1 | 23148.8 | 98810.9 | 0 |
| matched | 48756 | 48557 | 0 | 0 | 199 | 6439.2 | 34.5 | 10.8 | 11854.2 | 26746.1 | 13535.1 | 1373.2 | 73152.4 | 0 |
| tonic | 48756 | 48442 | 0 | 0 | 314 | 6438.5 | 38.9 | 8.5 | 11829.3 | 13290.8 | 1632.2 | 1389.9 | 26145.6 | 0 |
| limit | 48756 | 48409 | 0 | 0 | 347 | 6440.2 | 37.5 | 10.1 | 11851.0 | 13385.9 | 1849.9 | 1432.9 | 125025.8 | 0 |
| repeat | 48756 | 48269 | 0 | 0 | 487 | 6437.5 | 36.3 | 10.3 | 11813.6 | 13827.9 | 1890.2 | 1368.2 | 123794.2 | 0 |
| tonic2 | 48756 | 48235 | 0 | 0 | 521 | 6391.9 | 41.5 | 10.2 | 11914.3 | 72358.5 | 54838.2 | 11079.4 | 102560.2 | 0 |

Median paired QPS ratio and count of faster windows out of six. Ratios include incomplete delivery.

| Server | / base | / repeat | / tonic | / tonic2 |
|---|---:|---:|---:|---:|
| base | – | 0.998 (1) | 0.999 (3) | 1.000 (3) |
| repeat | 1.002 (5) | – | 1.000 (2) | 1.008 (4) |
| limit | 1.002 (5) | 1.000 (4) | 1.000 (4) | 1.008 (5) |
| matched | 1.000 (4) | 1.000 (3) | 1.000 (4) | 1.003 (4) |
| tonic2 | 1.000 (3) | 0.992 (2) | 1.000 (3) | – |

## overload with native client

| Server | Offered | OK | Failed | Named | Dropped | QPS | CPU | RSS | p50 | p99 | First | Lag p99 | Worst lag | Pass |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| base | 187500 | 156162 | 0 | 0 | 31338 | 20597.2 | 31.5 | 13.3 | 20077.0 | 62540.4 | 50702.5 | 1874.8 | 20247.8 | 0 |
| matched | 187500 | 157668 | 0 | 0 | 29832 | 20487.2 | 24.0 | 13.2 | 19742.9 | 59178.6 | 47153.5 | 1834.1 | 13071.9 | 0 |
| tonic | 187500 | 156655 | 0 | 0 | 30845 | 20293.5 | 28.8 | 11.7 | 20345.5 | 57526.6 | 46319.9 | 1757.2 | 47650.3 | 0 |
| limit | 187500 | 159376 | 0 | 0 | 28124 | 21310.2 | 24.8 | 13.4 | 19608.0 | 55781.9 | 44555.5 | 1777.7 | 102397.2 | 0 |
| repeat | 187500 | 160295 | 0 | 0 | 27205 | 20918.3 | 27.3 | 13.3 | 19654.9 | 57132.8 | 45878.5 | 1825.9 | 12226.4 | 0 |
| tonic2 | 187500 | 151588 | 0 | 0 | 35912 | 20194.4 | 28.8 | 12.2 | 20393.8 | 64997.0 | 51840.3 | 1849.2 | 90551.5 | 0 |

Median paired QPS ratio and count of faster windows out of six. Ratios include incomplete delivery.

| Server | / base | / repeat | / tonic | / tonic2 |
|---|---:|---:|---:|---:|
| base | – | 0.982 (1) | 1.009 (4) | 1.014 (5) |
| repeat | 1.018 (5) | – | 1.037 (4) | 1.042 (6) |
| limit | 1.032 (4) | 1.006 (3) | 1.022 (4) | 1.058 (5) |
| matched | 1.008 (4) | 0.976 (2) | 1.014 (4) | 1.036 (4) |
| tonic2 | 0.986 (1) | 0.959 (0) | 0.979 (3) | – |
