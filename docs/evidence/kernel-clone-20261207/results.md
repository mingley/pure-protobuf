# Generated clone results

CPU and wall measurements are nanoseconds per complete clone and drop. Each cell shows the median of 16 process batches. Stage order rotates and arm order alternates within each block. Each arm warms up with one eighth of its measured iteration count. Every recorded row is included.

## First capture

[320 raw process samples](first/timings.csv) · [cgroup before](first/cgroup-before.txt) · [cgroup after](first/cgroup-after.txt)

| Stage | Copies per batch | Rust baseline CPU / wall | Rust candidate CPU / wall | C upb CPU / wall | C++ CPU / wall |
|---|---:|---:|---:|---:|---:|
| empty | 180,000 | 45.7 / 46.0 | 43.6 / 43.9 | 28.2 / 28.3 | 38.6 / 38.6 |
| scalars | 120,000 | 87.2 / 87.2 | 66.3 / 66.4 | 63.9 / 64.0 | 39.2 / 39.3 |
| name | 80,000 | 175.4 / 176.2 | 106.7 / 107.0 | 85.5 / 85.9 | 70.6 / 70.9 |
| name8 | 48,000 | 482.2 / 482.9 | 107.2 / 107.5 | 84.0 / 84.1 | 71.8 / 72.2 |
| node4 | 62,000 | 259.0 / 260.5 | 201.0 / 201.7 | 205.3 / 205.5 | 61.8 / 62.1 |

Each ratio divides comparator cost by Rust candidate cost in the same block. A value above 1 means the candidate used less time. Columns give the full median, first eight and last eight block medians, then the number of individual blocks the candidate won.

| Stage | Comparator | CPU ratio full / first / last | CPU wins / 16 | Wall ratio full / first / last | Wall wins / 16 |
|---|---|---:|---:|---:|---:|
| empty | Rust baseline | 1.050 / 1.058 / 1.038 | 15 | 1.047 / 1.059 / 1.037 | 14 |
| empty | C upb | 0.656 / 0.661 / 0.649 | 0 | 0.651 / 0.661 / 0.642 | 0 |
| empty | C++ | 0.866 / 0.864 / 0.876 | 3 | 0.864 / 0.853 / 0.878 | 3 |
| scalars | Rust baseline | 1.329 / 1.335 / 1.274 | 16 | 1.334 / 1.334 / 1.388 | 16 |
| scalars | C upb | 0.969 / 0.962 / 0.974 | 3 | 0.967 / 0.964 / 0.973 | 3 |
| scalars | C++ | 0.591 / 0.584 / 0.591 | 0 | 0.590 / 0.583 / 0.590 | 0 |
| name | Rust baseline | 1.667 / 1.674 / 1.645 | 16 | 1.668 / 1.674 / 1.646 | 16 |
| name | C upb | 0.802 / 0.806 / 0.791 | 0 | 0.799 / 0.806 / 0.792 | 0 |
| name | C++ | 0.664 / 0.665 / 0.660 | 0 | 0.664 / 0.665 / 0.660 | 0 |
| name8 | Rust baseline | 4.427 / 4.347 / 4.489 | 16 | 4.470 / 4.354 / 4.510 | 16 |
| name8 | C upb | 0.803 / 0.803 / 0.803 | 1 | 0.802 / 0.803 / 0.802 | 1 |
| name8 | C++ | 0.678 / 0.666 / 0.694 | 2 | 0.680 / 0.668 / 0.694 | 2 |
| node4 | Rust baseline | 1.301 / 1.304 / 1.288 | 15 | 1.298 / 1.302 / 1.295 | 15 |
| node4 | C upb | 0.992 / 0.992 / 0.999 | 6 | 0.987 / 0.983 / 0.998 | 7 |
| node4 | C++ | 0.306 / 0.306 / 0.306 | 0 | 0.304 / 0.302 / 0.306 | 0 |

The cgroup recorded 17 throttled periods across 43 periods and 41,384 µs of additional throttled time. Across the 320 process batches, median wall/CPU was 1.001 and the maximum was 1.382. The cgroup counters include other processes.

## Repeat capture

[320 raw process samples](repeat/timings.csv) · [cgroup before](repeat/cgroup-before.txt) · [cgroup after](repeat/cgroup-after.txt)

| Stage | Copies per batch | Rust baseline CPU / wall | Rust candidate CPU / wall | C upb CPU / wall | C++ CPU / wall |
|---|---:|---:|---:|---:|---:|
| empty | 180,000 | 44.5 / 44.6 | 43.3 / 43.8 | 28.2 / 28.5 | 37.7 / 37.8 |
| scalars | 120,000 | 87.4 / 87.6 | 66.7 / 66.7 | 62.7 / 62.7 | 39.1 / 39.2 |
| name | 80,000 | 171.7 / 172.1 | 109.6 / 109.7 | 87.4 / 87.8 | 71.5 / 71.5 |
| name8 | 48,000 | 472.1 / 472.5 | 105.3 / 105.5 | 84.4 / 84.7 | 70.4 / 70.6 |
| node4 | 62,000 | 253.9 / 255.9 | 198.1 / 198.2 | 193.8 / 194.0 | 61.7 / 61.8 |

Each ratio divides comparator cost by Rust candidate cost in the same block. A value above 1 means the candidate used less time. Columns give the full median, first eight and last eight block medians, then the number of individual blocks the candidate won.

| Stage | Comparator | CPU ratio full / first / last | CPU wins / 16 | Wall ratio full / first / last | Wall wins / 16 |
|---|---|---:|---:|---:|---:|
| empty | Rust baseline | 1.035 / 1.035 / 1.035 | 14 | 1.030 / 1.040 / 1.018 | 14 |
| empty | C upb | 0.663 / 0.665 / 0.650 | 0 | 0.663 / 0.665 / 0.652 | 1 |
| empty | C++ | 0.879 / 0.879 / 0.879 | 1 | 0.875 / 0.880 / 0.858 | 1 |
| scalars | Rust baseline | 1.268 / 1.345 / 1.252 | 16 | 1.268 / 1.346 / 1.252 | 15 |
| scalars | C upb | 0.941 / 0.960 / 0.919 | 1 | 0.942 / 0.964 / 0.914 | 1 |
| scalars | C++ | 0.591 / 0.592 / 0.581 | 0 | 0.589 / 0.592 / 0.581 | 0 |
| name | Rust baseline | 1.609 / 1.585 / 1.623 | 16 | 1.603 / 1.573 / 1.628 | 16 |
| name | C upb | 0.824 / 0.788 / 0.840 | 1 | 0.826 / 0.790 / 0.844 | 1 |
| name | C++ | 0.667 / 0.656 / 0.699 | 1 | 0.667 / 0.651 / 0.700 | 1 |
| name8 | Rust baseline | 4.358 / 4.298 / 4.447 | 16 | 4.331 / 4.300 / 4.439 | 16 |
| name8 | C upb | 0.801 / 0.806 / 0.798 | 0 | 0.809 / 0.813 / 0.799 | 0 |
| name8 | C++ | 0.676 / 0.669 / 0.691 | 0 | 0.673 / 0.669 / 0.691 | 0 |
| node4 | Rust baseline | 1.306 / 1.319 / 1.294 | 15 | 1.308 / 1.326 / 1.294 | 15 |
| node4 | C upb | 0.992 / 0.951 / 1.010 | 7 | 0.992 / 0.950 / 1.009 | 7 |
| node4 | C++ | 0.304 / 0.302 / 0.311 | 0 | 0.304 / 0.302 / 0.311 | 0 |

The cgroup recorded 15 throttled periods across 44 periods and 24,003 µs of additional throttled time. Across the 320 process batches, median wall/CPU was 1.001 and the maximum was 2.195. The cgroup counters include other processes.

## Allocation requests per clone

Cells give positive allocation requests / requested bytes / frees. Every total at 512 clones exactly doubled the corresponding total at 256. Rust counts global heap requests including reallocations, C upb counts its global allocator, and C++ counts global operator new/delete calls including calls from its shared protobuf library. Requested bytes exclude allocator bookkeeping and retained capacity. [Raw totals](allocations.csv) · [C++ counter controls](cpp/allocation/README.md)

| Stage | Rust baseline | Rust candidate | C upb | C++ |
|---|---:|---:|---:|---:|
| empty | 2 / 208 / 2 | 2 / 208 / 2 | 1 / 360 / 1 | 1 / 256 / 1 |
| scalars | 6 / 412 / 6 | 4 / 310 / 4 | 1 / 360 / 1 | 1 / 256 / 1 |
| name | 12 / 2,378 / 11 | 7 / 1,305 / 7 | 2 / 1,400 / 2 | 3 / 1,521 / 3 |
| name8 | 26 / 9,866 / 25 | 7 / 1,305 / 7 | 2 / 1,400 / 2 | 3 / 1,521 / 3 |
| node4 | 21 / 768 / 21 | 13 / 632 / 13 | 1 / 360 / 1 | 1 / 256 / 1 |
