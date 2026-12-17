# Which improvements repeated?

CPU ratios above 1 favor the new Rust build. The last column counts
orders where the new build took less CPU than **both** earlier Rust launches.
Each row uses the same 24 launch orders on both builds.

| Case | Allocator | Build 1 old / new | Build 2 old / new | Old / repeat | Faster than both |
| --- | --- | ---: | ---: | ---: | ---: |
| unique8 | glibc | 0.997× | 1.022× | 1.014× | 22/48 |
| unique256 | glibc | 1.024× | 0.988× | 1.001× | 20/48 |
| unique1024 | glibc | 1.004× | 0.978× | 0.994× | 14/48 |
| empty1024 | glibc | 1.171× | 0.877× | 0.996× | 25/48 |
| pairs1024 | glibc | 1.104× | 1.073× | 1.003× | 43/48 |
| same1024 | glibc | 1.007× | 0.990× | 1.006× | 13/48 |
| sentinel1024 | glibc | 1.034× | 0.979× | 1.008× | 19/48 |
| split1024 | glibc | 1.004× | 0.995× | 0.996× | 18/48 |
| long32 | glibc | 1.013× | 0.993× | 1.006× | 16/48 |
| draw4 | glibc | 1.004× | 0.987× | 0.996× | 17/48 |
| draw16 | glibc | 1.007× | 0.985× | 0.995× | 15/48 |
| draw32 | glibc | 1.002× | 0.994× | 1.000× | 17/48 |
| labels16 | glibc | 0.998× | 1.004× | 1.008× | 17/48 |
| unique8 | jemalloc | 1.015× | 1.006× | 1.005× | 18/48 |
| unique256 | jemalloc | 1.042× | 0.958× | 1.000× | 20/48 |
| unique1024 | jemalloc | 1.033× | 0.948× | 0.993× | 22/48 |
| empty1024 | jemalloc | 1.167× | 0.884× | 1.008× | 21/48 |
| pairs1024 | jemalloc | 1.220× | 1.152× | 0.996× | 46/48 |
| same1024 | jemalloc | 1.021× | 0.979× | 1.012× | 18/48 |
| sentinel1024 | jemalloc | 1.063× | 0.955× | 0.996× | 23/48 |
| split1024 | jemalloc | 1.045× | 0.952× | 0.996× | 21/48 |
| long32 | jemalloc | 0.984× | 1.033× | 1.018× | 16/48 |
| draw4 | jemalloc | 1.000× | 1.014× | 1.013× | 17/48 |
| draw16 | jemalloc | 1.006× | 0.978× | 1.023× | 16/48 |
| draw32 | jemalloc | 0.996× | 1.002× | 1.021× | 12/48 |
| labels16 | jemalloc | 1.017× | 0.989× | 0.973× | 18/48 |

## Target coverage against the same C timings

All available orders must reach 1.5× C, including longer and allocator
checks. The two earlier columns run the same Rust executable.

| Operation | Earlier | Repeat | New |
| --- | ---: | ---: | ---: |
| parse | 5/57 | 3/57 | 5/57 |
| clone | 9/57 | 10/57 | 10/57 |

## Which cases changed qualification?

A row appears when at least one Rust arm cleared every pair and another
missed. Fractions count pairs reaching 1.5× C. The last two columns
give median paired CPU ratios against the new Rust build.

| Operation | Input | Earlier | Repeat | New | Earlier / new | Repeat / new |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | numeric/f6-256 | 48/48 | 47/48 | 48/48 | 0.997× | 0.991× |
| parse | extras/same1024 | 48/48 | 44/48 | 47/48 | 1.008× | 1.008× |
| parse | extras/draw16 | 68/72 | 71/72 | 72/72 | 0.996× | 0.993× |
| clone | bytes/b1024-8 | 48/48 | 45/48 | 48/48 | 0.996× | 1.004× |
| clone | extras/same1024 | 95/96 | 95/96 | 96/96 | 1.004× | 0.993× |
| clone | extras/draw16 | 119/120 | 120/120 | 118/120 | 0.993× | 0.998× |
| clone | extras/labels16 | 95/96 | 96/96 | 95/96 | 1.000× | 1.020× |
