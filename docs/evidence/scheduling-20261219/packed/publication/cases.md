Median CPU ns per field. Savings are paired OnceLock minus OnceCell.

| Build | Input | Reads | OnceLock | OnceCell | Saved | Lock first | Cell first | Cell wins |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| default | packed_int32_8 | 1 | 69.04 | 69.39 | 0.24 | 0.25 | -1.26 | 5/8 |
| default | packed_int32_8 | 2 | 70.71 | 72.95 | -1.31 | -1.00 | -1.84 | 1/8 |
| default | packed_int32_8 | 8 | 87.23 | 90.69 | -4.29 | -1.79 | -5.81 | 1/8 |
| default | packed_uint32_8 | 1 | 70.12 | 68.16 | 3.45 | 3.07 | 3.45 | 6/8 |
| default | packed_uint32_8 | 2 | 83.77 | 71.99 | 14.49 | 16.50 | 10.96 | 8/8 |
| default | packed_uint32_8 | 8 | 96.49 | 87.20 | 10.91 | 10.91 | 10.50 | 7/8 |
| default | shuffled_int32_8 | 1 | 83.90 | 81.11 | 1.88 | 2.09 | 1.76 | 6/8 |
| default | shuffled_int32_8 | 2 | 88.16 | 89.68 | -2.64 | -0.76 | -6.37 | 2/8 |
| default | shuffled_int32_8 | 8 | 118.09 | 123.15 | -3.58 | -0.77 | -7.34 | 3/8 |
| default | shuffled_uint32_8 | 1 | 93.77 | 85.82 | 8.02 | 13.26 | -3.42 | 5/8 |
| default | shuffled_uint32_8 | 2 | 93.14 | 94.39 | -1.50 | -3.53 | 0.43 | 3/8 |
| default | shuffled_uint32_8 | 8 | 115.31 | 125.34 | -9.18 | -9.53 | -9.18 | 0/8 |
| fat | packed_int32_8 | 1 | 67.75 | 67.64 | -0.09 | 1.12 | -0.95 | 4/8 |
| fat | packed_int32_8 | 2 | 69.29 | 69.74 | -0.72 | 1.34 | -1.58 | 3/8 |
| fat | packed_int32_8 | 8 | 84.32 | 87.98 | -5.68 | -2.42 | -8.93 | 1/8 |
| fat | packed_uint32_8 | 1 | 64.83 | 65.10 | 0.05 | -0.46 | 0.05 | 4/8 |
| fat | packed_uint32_8 | 2 | 66.20 | 66.59 | -0.28 | -0.11 | -0.48 | 3/8 |
| fat | packed_uint32_8 | 8 | 78.01 | 79.07 | 0.70 | 0.70 | -0.50 | 5/8 |
| fat | shuffled_int32_8 | 1 | 81.44 | 79.26 | 0.84 | 0.08 | 3.21 | 5/8 |
| fat | shuffled_int32_8 | 2 | 86.07 | 86.01 | 1.75 | 3.77 | -0.99 | 5/8 |
| fat | shuffled_int32_8 | 8 | 115.23 | 115.07 | -1.21 | -0.61 | -1.21 | 4/8 |
| fat | shuffled_uint32_8 | 1 | 84.77 | 82.95 | 1.22 | 0.86 | 2.34 | 6/8 |
| fat | shuffled_uint32_8 | 2 | 87.03 | 88.42 | -0.18 | -2.87 | 0.75 | 4/8 |
| fat | shuffled_uint32_8 | 8 | 113.41 | 112.26 | 0.94 | 0.94 | 1.30 | 6/8 |
