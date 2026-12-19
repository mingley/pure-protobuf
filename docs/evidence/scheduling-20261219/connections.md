# Connection count and client ownership

[Methods and replay](README.md#replaying-the-transport-comparisons) · Prost 0.14.4 on both ends · Tonic 0.14.6

RPC/s and paired median ratios over eight blocks. Higher rates, lower
CPU and fewer voluntary client context switches generally favor the
change. The p99 column needs at least 10,000 calls per block. Wins count
blocks with higher throughput. CPU, switches and p99 compare the second
column of rates to the first within each block. The last two studies
change only the native client. Each server uses its stock binary.

## Four connections against one

[One connection](pool-1.csv) · [Four connections](pool-4.csv) · [Socket counts](connections.csv) · [Tonic at equal counts](pool-peers.md)

| Client → server | Work | One | Four | Rate | Wins | Client CPU | Server CPU | Switches | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| native → native | unary × 1 | 60,691 | 95,002 | 1.470× | 7/8 | -10.8% | +36.4% | -83.2% | -23.2% |
| native → native | server_stream × 2 | 37,639 | 77,117 | 2.075× | 8/8 | -34.7% | -36.2% | -78.9% | -48.4% |
| native → native | server_stream × 4 | 36,559 | 71,888 | 1.955× | 8/8 | -17.0% | -30.6% | -81.7% | -43.6% |
| native → native | server_stream × 8 | 32,870 | 68,387 | 1.847× | 8/8 | -22.8% | -29.6% | -79.5% | -42.6% |
| native → native | server_stream × 128 | 5,367 | 6,583 | 1.276× | 8/8 | -17.5% | -6.1% | -17.5% | — |
| native → native | client_stream × 8 | 50,375 | 91,477 | 2.227× | 8/8 | -25.4% | -18.0% | -84.4% | -45.0% |
| native → native | client_stream × 128 | 6,426 | 10,791 | 1.505× | 7/8 | -9.9% | -1.9% | -57.4% | — |
| native → native | bidi × 8 | 8,173 | 14,103 | 1.818× | 7/8 | -18.2% | -21.3% | -65.8% | — |
| native → native | bidi_pipelined × 128 | 7,259 | 5,318 | 0.831× | 2/8 | +4.3% | +13.3% | -4.3% | — |
| native → tonic | unary × 1 | 42,374 | 86,095 | 1.922× | 8/8 | -36.2% | -25.4% | -74.9% | -47.0% |
| native → tonic | server_stream × 2 | 39,818 | 62,612 | 1.490× | 8/8 | -14.6% | +3.8% | -72.0% | -35.0% |
| native → tonic | server_stream × 4 | 36,021 | 62,265 | 1.704× | 8/8 | -20.4% | -11.7% | -71.6% | -42.6% |
| native → tonic | server_stream × 8 | 33,037 | 51,001 | 1.622× | 8/8 | -16.1% | -11.5% | -66.0% | -39.4% |
| native → tonic | server_stream × 128 | 4,207 | 9,376 | 2.139× | 8/8 | -21.0% | -32.0% | -38.6% | — |
| native → tonic | client_stream × 8 | 37,973 | 90,443 | 2.181× | 8/8 | -38.4% | -31.6% | -81.6% | -58.1% |
| native → tonic | client_stream × 128 | 6,613 | 15,876 | 2.278× | 7/8 | -34.1% | -29.3% | -78.1% | — |
| native → tonic | bidi × 8 | 8,060 | 13,187 | 1.696× | 8/8 | -20.1% | -12.6% | -60.9% | — |
| native → tonic | bidi_pipelined × 128 | 3,711 | 5,051 | 1.265× | 7/8 | -2.6% | -10.0% | -42.0% | — |
| tonic → native | unary × 1 | 38,435 | 51,293 | 1.531× | 8/8 | -9.5% | -31.1% | -86.6% | -31.8% |
| tonic → native | server_stream × 2 | 30,896 | 48,307 | 1.563× | 8/8 | -25.5% | -29.4% | -83.2% | -31.0% |
| tonic → native | server_stream × 4 | 32,039 | 51,546 | 1.469× | 7/8 | -17.1% | -31.2% | -86.2% | -18.1% |
| tonic → native | server_stream × 8 | 27,495 | 39,500 | 1.413× | 8/8 | -20.5% | -29.2% | -79.9% | -17.2% |
| tonic → native | server_stream × 128 | 5,742 | 8,549 | 1.373× | 7/8 | -8.4% | -7.9% | -28.6% | — |
| tonic → native | client_stream × 8 | 30,968 | 58,755 | 1.686× | 8/8 | -21.6% | -16.8% | -82.9% | -46.5% |
| tonic → native | client_stream × 128 | 5,767 | 11,737 | 1.768× | 8/8 | -26.1% | -12.4% | -44.7% | — |
| tonic → native | bidi × 8 | 7,796 | 12,556 | 1.593× | 8/8 | -8.8% | -20.7% | -71.7% | — |
| tonic → native | bidi_pipelined × 128 | 3,639 | 4,985 | 1.360× | 8/8 | -19.0% | -5.1% | -33.4% | — |
| tonic → tonic | unary × 1 | 32,417 | 51,195 | 1.609× | 8/8 | -16.9% | -29.3% | -86.8% | -46.5% |
| tonic → tonic | server_stream × 2 | 31,472 | 49,803 | 1.613× | 8/8 | -23.0% | -17.9% | -83.5% | -26.5% |
| tonic → tonic | server_stream × 4 | 31,448 | 47,195 | 1.512× | 8/8 | -13.2% | -7.2% | -85.8% | -27.9% |
| tonic → tonic | server_stream × 8 | 26,836 | 40,510 | 1.482× | 8/8 | -21.2% | -10.7% | -83.0% | -16.9% |
| tonic → tonic | server_stream × 128 | 4,098 | 8,732 | 2.119× | 8/8 | -33.9% | -34.9% | -65.5% | — |
| tonic → tonic | client_stream × 8 | 33,577 | 39,640 | 1.375× | 6/8 | -4.7% | -22.3% | -73.6% | -8.7% |
| tonic → tonic | client_stream × 128 | 6,613 | 14,045 | 1.894× | 8/8 | -26.9% | -43.1% | -34.3% | — |
| tonic → tonic | bidi × 8 | 7,778 | 12,763 | 1.695× | 8/8 | -18.8% | -4.9% | -60.0% | — |
| tonic → tonic | bidi_pipelined × 128 | 3,337 | 4,977 | 1.492× | 6/8 | -5.0% | -21.0% | -34.2% | — |

## Shared sender on one connection

[Samples](sender.csv) · [Implementation](sender.patch) · [Profiles](README.md#sharing-sender-ownership)

| Server | Work | Stock | Shared | Rate | Wins | Client CPU | Server CPU | Switches | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| native | unary × 1 | 68,331 | 80,811 | 1.035× | 5/8 | -3.1% | +0.0% | -2.8% | -4.7% |
| native | server_stream × 2 | 39,904 | 41,272 | 1.025× | 5/8 | -16.4% | +2.8% | +5.2% | -4.0% |
| native | server_stream × 4 | 37,515 | 39,022 | 1.042× | 6/8 | -2.1% | -7.4% | -3.1% | -1.0% |
| native | server_stream × 8 | 33,979 | 37,661 | 1.086× | 6/8 | +1.3% | -8.2% | -9.9% | -7.9% |
| native | server_stream × 128 | 5,465 | 6,113 | 1.051× | 5/8 | -8.1% | -5.6% | -10.6% | — |
| native | client_stream × 8 | 44,723 | 40,705 | 0.916× | 2/8 | +7.3% | +3.8% | +0.6% | +8.0% |
| native | client_stream × 128 | 6,582 | 7,104 | 1.051× | 5/8 | -9.0% | -2.0% | -10.9% | — |
| native | bidi × 8 | 7,951 | 8,293 | 0.998× | 4/8 | -6.4% | +2.1% | +2.0% | — |
| native | bidi_pipelined × 128 | 4,385 | 4,511 | 1.022× | 5/8 | -2.0% | -2.4% | +3.5% | — |
| tonic | unary × 1 | 44,497 | 44,757 | 1.029× | 5/8 | -5.1% | -1.0% | -0.8% | -4.1% |
| tonic | server_stream × 2 | 41,684 | 39,854 | 0.948× | 2/8 | +7.5% | +3.0% | +3.8% | +7.1% |
| tonic | server_stream × 4 | 36,756 | 41,075 | 1.115× | 6/8 | -5.9% | -14.5% | -5.1% | -7.8% |
| tonic | server_stream × 8 | 36,247 | 33,954 | 1.010× | 4/8 | -3.6% | +1.0% | +2.2% | -0.9% |
| tonic | server_stream × 128 | 4,146 | 4,198 | 1.162× | 5/8 | +9.8% | -10.0% | -9.0% | — |
| tonic | client_stream × 8 | 39,204 | 42,703 | 1.027× | 5/8 | +2.9% | -1.2% | +0.2% | -12.0% |
| tonic | client_stream × 128 | 6,892 | 6,402 | 0.929× | 3/8 | -2.6% | -2.8% | -0.7% | — |
| tonic | bidi × 8 | 8,022 | 7,790 | 0.943× | 3/8 | +4.7% | +0.0% | -3.9% | — |
| tonic | bidi_pipelined × 128 | 3,621 | 4,060 | 1.104× | 5/8 | -0.2% | -17.8% | -17.7% | — |

## First idle connection in a pool of four

[Samples](picker.csv) · [Implementation and isolated costs](picker/)

| Server | Work | Stock | Picker | Rate | Wins | Client CPU | Server CPU | Switches | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| native | unary × 1 | 113,663 | 115,757 | 1.057× | 5/8 | -6.1% | -8.7% | -1.5% | -7.7% |
| native | server_stream × 2 | 81,122 | 82,997 | 1.061× | 5/8 | -3.6% | -7.0% | +0.2% | -9.5% |
| native | server_stream × 4 | 71,217 | 72,525 | 1.001× | 4/8 | -2.2% | +0.0% | -7.5% | -2.0% |
| native | server_stream × 8 | 65,395 | 63,986 | 0.995× | 4/8 | +2.0% | +8.2% | +13.9% | -1.8% |
| native | server_stream × 128 | 6,500 | 8,092 | 1.121× | 7/8 | +4.0% | -3.4% | -5.3% | — |
| native | client_stream × 8 | 76,592 | 78,277 | 0.994× | 4/8 | -0.3% | +9.9% | -2.7% | -2.3% |
| native | client_stream × 128 | 12,961 | 13,246 | 0.948× | 3/8 | +7.8% | -4.9% | +0.1% | — |
| native | bidi × 8 | 13,863 | 13,954 | 1.037× | 6/8 | -5.5% | -1.8% | +0.0% | — |
| native | bidi_pipelined × 128 | 6,194 | 5,576 | 1.023× | 5/8 | -2.4% | +9.4% | -0.8% | — |
| tonic | unary × 1 | 86,046 | 88,053 | 0.987× | 2/8 | +6.1% | +3.1% | +4.3% | +4.7% |
| tonic | server_stream × 2 | 71,774 | 72,827 | 0.977× | 3/8 | +11.9% | +1.9% | +3.3% | +7.1% |
| tonic | server_stream × 4 | 59,324 | 61,361 | 0.972× | 2/8 | +1.4% | +0.0% | +5.5% | +1.2% |
| tonic | server_stream × 8 | 56,733 | 53,829 | 1.055× | 5/8 | -0.8% | -11.2% | -14.3% | -8.9% |
| tonic | server_stream × 128 | 8,790 | 9,420 | 1.004× | 4/8 | +0.0% | -1.1% | -7.8% | — |
| tonic | client_stream × 8 | 74,187 | 73,953 | 0.990× | 4/8 | -4.0% | +2.7% | +8.2% | +1.6% |
| tonic | client_stream × 128 | 15,593 | 11,822 | 0.932× | 2/8 | +4.5% | +9.5% | +8.3% | — |
| tonic | bidi × 8 | 13,148 | 14,121 | 1.026× | 5/8 | -3.3% | -1.7% | -0.2% | — |
| tonic | bidi_pipelined × 128 | 6,805 | 5,203 | 0.781× | 2/8 | +23.2% | +29.8% | +28.6% | — |
