# Eight requests per upload

Each row changes the indicated endpoint from previous to current except the last, which compares the current native pair with Tonic. All comparisons use matched blocks. Wins count higher RPC/s. Positive changes in process CPU or call p99 are worse. CPU includes warmup. See the [method](README.md#longer-upload-runs).

[Client counters](client-usage.csv) use getrusage on child exit. In the tables, native is 9561e101 and before is eb064ec5. The paired CPU columns above each counter table use process clock ticks.

## prost · 16,384 calls

[Samples](prost.csv) · 6 blocks · 8 warmup calls

| Comparison | RPC/s | Wins | Client CPU | Server CPU | Call p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Server with previous client | 0.799× | 2/6 | +27.0% | +2.4% | +23.5% |
| Client with previous server | 0.795× | 0/6 | +25.6% | +2.3% | +38.1% |
| Server with Tonic client | 1.033× | 3/6 | +0.0% | −8.8% | −1.1% |
| Client with Tonic server | 0.776× | 0/6 | +60.8% | +4.0% | +12.3% |
| Pair vs previous | 0.626× | 0/6 | +65.8% | +26.8% | +45.5% |
| Pair vs Tonic | 1.062× | 5/6 | −4.4% | −56.8% | −11.5% |

Client resource medians per measured call, including warmup.

| Client | Server | User µs | System µs | Voluntary switches | Involuntary switches |
| --- | --- | ---: | ---: | ---: | ---: |
| before | before | 9.913 | 14.748 | 0.886 | 0.001 |
| before | native | 14.982 | 14.964 | 1.000 | 0.001 |
| before | tonic | 9.789 | 13.810 | 0.965 | 0.001 |
| native | before | 14.902 | 16.350 | 1.066 | 0.001 |
| native | native | 20.314 | 20.110 | 1.277 | 0.002 |
| native | tonic | 21.319 | 18.257 | 1.293 | 0.001 |
| tonic | before | 26.807 | 17.363 | 0.960 | 0.002 |
| tonic | native | 22.822 | 19.762 | 0.987 | 0.002 |
| tonic | tonic | 23.613 | 20.316 | 1.059 | 0.002 |

## prost · 65,536 calls

[Samples](uploads-prost.csv) · 8 blocks · 64 warmup calls

| Comparison | RPC/s | Wins | Client CPU | Server CPU | Call p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Server with previous client | 0.960× | 4/8 | +3.2% | +7.5% | +4.0% |
| Client with previous server | 0.863× | 3/8 | +16.2% | +9.4% | +8.4% |
| Server with Tonic client | 0.948× | 3/8 | +7.6% | +3.1% | +4.2% |
| Client with Tonic server | 0.942× | 3/8 | −1.0% | +7.1% | −0.1% |
| Pair vs previous | 0.987× | 4/8 | +0.5% | +4.0% | −1.7% |
| Pair vs Tonic | 1.873× | 8/8 | −51.5% | −63.5% | −34.3% |

Client resource medians per measured call, including warmup.

| Client | Server | User µs | System µs | Voluntary switches | Involuntary switches |
| --- | --- | ---: | ---: | ---: | ---: |
| before | before | 12.729 | 13.859 | 0.976 | 0.002 |
| before | native | 13.447 | 16.167 | 0.978 | 0.002 |
| before | tonic | 13.794 | 15.471 | 1.073 | 0.003 |
| native | before | 13.814 | 16.227 | 1.017 | 0.002 |
| native | native | 11.131 | 14.317 | 0.927 | 0.002 |
| native | tonic | 12.942 | 15.076 | 1.057 | 0.002 |
| tonic | before | 24.563 | 19.420 | 0.925 | 0.002 |
| tonic | native | 30.719 | 19.806 | 1.010 | 0.002 |
| tonic | tonic | 29.953 | 20.316 | 1.018 | 0.002 |

## pbrs · 16,384 calls

[Samples](pbrs.csv) · 6 blocks · 8 warmup calls

| Comparison | RPC/s | Wins | Client CPU | Server CPU | Call p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Server with previous client | 1.026× | 4/6 | +0.1% | +1.9% | +11.0% |
| Client with previous server | 0.834× | 2/6 | +23.6% | +5.5% | +16.1% |
| Server with Tonic client | 0.992× | 3/6 | +0.6% | +4.5% | +8.0% |
| Client with Tonic server | 0.846× | 2/6 | +19.5% | +0.0% | +15.1% |
| Pair vs previous | 0.818× | 1/6 | +32.1% | +9.2% | +28.5% |
| Pair vs Tonic | 1.246× | 6/6 | −25.1% | −56.3% | −9.0% |

Client resource medians per measured call, including warmup.

| Client | Server | User µs | System µs | Voluntary switches | Involuntary switches |
| --- | --- | ---: | ---: | ---: | ---: |
| before | before | 12.005 | 15.723 | 0.966 | 0.002 |
| before | native | 15.023 | 18.067 | 1.140 | 0.001 |
| before | tonic | 17.141 | 16.829 | 1.180 | 0.001 |
| native | before | 14.762 | 17.861 | 1.063 | 0.002 |
| native | native | 19.752 | 17.324 | 1.154 | 0.001 |
| native | tonic | 20.768 | 17.059 | 1.261 | 0.002 |
| tonic | before | 32.850 | 20.680 | 1.034 | 0.002 |
| tonic | native | 24.304 | 19.724 | 0.925 | 0.002 |
| tonic | tonic | 26.397 | 21.865 | 1.054 | 0.002 |

## pbrs · 65,536 calls

[Samples](uploads-pbrs.csv) · 8 blocks · 64 warmup calls

| Comparison | RPC/s | Wins | Client CPU | Server CPU | Call p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Server with previous client | 1.001× | 4/8 | +4.0% | +0.9% | +3.9% |
| Client with previous server | 0.976× | 3/8 | +2.7% | +5.6% | −2.9% |
| Server with Tonic client | 0.906× | 3/8 | +7.8% | +0.9% | +7.7% |
| Client with Tonic server | 0.936× | 3/8 | +7.9% | +8.0% | +0.2% |
| Pair vs previous | 0.950× | 3/8 | +5.8% | −2.1% | +3.8% |
| Pair vs Tonic | 1.636× | 8/8 | −41.7% | −59.1% | −29.2% |

Client resource medians per measured call, including warmup.

| Client | Server | User µs | System µs | Voluntary switches | Involuntary switches |
| --- | --- | ---: | ---: | ---: | ---: |
| before | before | 14.991 | 15.435 | 1.020 | 0.002 |
| before | native | 14.875 | 15.938 | 1.017 | 0.002 |
| before | tonic | 13.913 | 16.543 | 1.081 | 0.002 |
| native | before | 13.781 | 15.217 | 1.004 | 0.002 |
| native | native | 15.937 | 17.253 | 1.110 | 0.002 |
| native | tonic | 16.716 | 17.061 | 1.160 | 0.002 |
| tonic | before | 29.770 | 19.801 | 0.989 | 0.002 |
| tonic | native | 32.594 | 21.682 | 0.997 | 0.002 |
| tonic | tonic | 32.888 | 20.617 | 1.058 | 0.002 |
