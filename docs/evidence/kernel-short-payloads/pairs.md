# Which improvements repeated?

CPU ratios above 1 favor the new Rust build. The last column counts
orders where the new build took less CPU than **both** earlier Rust launches.
Each row uses the same 24 launch orders on both builds.

| Case | Allocator | Build 1 old / new | Build 2 old / new | Old / repeat | Faster than both |
| --- | --- | ---: | ---: | ---: | ---: |
| unique8 | glibc | 1.006× | 0.998× | 1.000× | 16/48 |
| unique256 | glibc | 1.124× | 1.074× | 0.998× | 43/48 |
| unique1024 | glibc | 1.117× | 1.088× | 1.002× | 46/48 |
| empty1024 | glibc | 0.855× | 1.176× | 0.999× | 17/48 |
| pairs1024 | glibc | 1.026× | 0.997× | 1.008× | 21/48 |
| same1024 | glibc | 0.994× | 0.997× | 1.005× | 18/48 |
| sentinel1024 | glibc | 1.107× | 1.084× | 1.000× | 47/48 |
| split1024 | glibc | 1.108× | 1.089× | 0.996× | 46/48 |
| long32 | glibc | 1.023× | 0.999× | 1.005× | 23/48 |
| draw4 | glibc | 1.003× | 1.007× | 1.003× | 22/48 |
| draw16 | glibc | 0.993× | 1.001× | 0.995× | 21/48 |
| draw32 | glibc | 1.011× | 0.990× | 1.001× | 14/48 |
| labels16 | glibc | 0.999× | 0.995× | 1.005× | 13/48 |
| unique8 | jemalloc | 1.004× | 1.004× | 0.996× | 20/48 |
| unique256 | jemalloc | 1.238× | 1.181× | 0.990× | 42/48 |
| unique1024 | jemalloc | 1.233× | 1.171× | 0.995× | 47/48 |
| empty1024 | jemalloc | 0.865× | 1.157× | 1.001× | 19/48 |
| pairs1024 | jemalloc | 1.002× | 1.014× | 1.005× | 19/48 |
| same1024 | jemalloc | 0.996× | 0.954× | 0.991× | 8/48 |
| sentinel1024 | jemalloc | 1.224× | 1.182× | 0.990× | 47/48 |
| split1024 | jemalloc | 1.222× | 1.197× | 1.011× | 48/48 |
| long32 | jemalloc | 0.981× | 1.015× | 1.007× | 16/48 |
| draw4 | jemalloc | 1.004× | 1.015× | 1.007× | 14/48 |
| draw16 | jemalloc | 0.993× | 1.003× | 1.019× | 15/48 |
| draw32 | jemalloc | 1.008× | 1.020× | 0.986× | 22/48 |
| labels16 | jemalloc | 0.989× | 0.987× | 1.002× | 14/48 |

## Target coverage against the same C timings

All available orders must reach 1.5× C, including longer and allocator
checks. The two earlier columns run the same Rust executable.

| Operation | Earlier | Repeat | New |
| --- | ---: | ---: | ---: |
| parse | 6/57 | 4/57 | 4/57 |
| clone | 10/57 | 8/57 | 6/57 |

## Which cases changed qualification?

A row appears when at least one Rust arm cleared every pair and another
missed. Fractions count pairs reaching 1.5× C. The last two columns
give median paired CPU ratios against the new Rust build.

| Operation | Input | Earlier | Repeat | New | Earlier / new | Repeat / new |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | bytes/b1024-8 | 48/48 | 46/48 | 46/48 | 1.008× | 0.989× |
| parse | extras/same1024 | 72/72 | 71/72 | 71/72 | 0.996× | 0.995× |
| parse | extras/draw4 | 46/48 | 48/48 | 47/48 | 1.000× | 1.006× |
| parse | extras/labels16 | 72/72 | 71/72 | 72/72 | 0.993× | 0.995× |
| clone | numeric/f2-256 | 72/72 | 72/72 | 71/72 | 0.994× | 0.997× |
| clone | bytes/b1024-8 | 72/72 | 72/72 | 69/72 | 1.002× | 0.995× |
| clone | extras/same1024 | 96/96 | 95/96 | 95/96 | 0.983× | 0.999× |
| clone | extras/draw16 | 96/96 | 95/96 | 94/96 | 0.999× | 1.004× |
