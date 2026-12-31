# Arena storage for lists of records · December 31, 2026

**Decision: do not land it.** In simulation an arena parses `orders_128` up to
1.34× faster and still trails C upb. Single mixed records get slower.

## Question

Each record in `orders_128` makes seven allocations: a box for its cold
fields, its nested message, its packed integers, and a header and a vector for
both the tags and the map. C upb puts all of them in an arena. Would an arena
under the native messages close the gap of 0.69× C upb?

## Method

This was a simulation, not a working arena. [sim.c](sim.c) replaces `malloc`
for exactly the sizes of those seven allocations and leaves the `pbrs` build
unchanged. That is cheaper than a real arena, which also needs a pointer type
that knows its arena. [run.py](run.py) ran eight blocks on one core of the
Intel host of the [record comparison](../native-nested-20261231/). Speedups
are medians of paired ratios against glibc malloc.

| Storage | `orders_128` parse | `orders_128` full read | `orders_8` parse | `rpc_mixed` parse | `rpc_mixed` build |
| --- | ---: | ---: | ---: | ---: | ---: |
| glibc malloc, ns | 69,649 | 86,571 | 3,357 | 607 | 621 |
| Thread cache for the five boxes | 1.21× | 1.17× | 1.06× | 1.02× | 1.02× |
| Thread cache for all seven | 1.39× | 1.26× | 1.11× | 1.04× | 1.04× |
| Arena, one atomic release per value | 1.34× | 1.24× | 1.03× | 0.95× | 0.99× |
| Arena, release without atomics | 1.37× | 1.26× | 1.05× | 0.98× | 1.00× |
| C upb | 1.45× | 1.39× | 1.04× | 0.93× | 0.81× |

## Reasons

- **It does not win clearly.** Even without atomics the arena stays behind C
  upb, and FASTTABLE parses `orders_128` 1.8× faster than pbrs.
- **It slows a common case.** A single mixed record parses at 0.95×.
- **An allocator gives the same gain without a redesign.** The slow part is
  glibc once a list holds more blocks of a size than its thread cache. With
  mimalloc 0.1 as the global allocator, the same benchmark parsed in about 54
  µs against 69. Prost gained more, from 122 to 75.
- **It conflicts with the API and the memory bound.** A v4 message is an owned
  value that can leave its list and move to another thread. Each value would
  have to keep its whole arena chunk alive, which is the retention that
  cloned strings just stopped causing. Mutable repeated fields also work on a
  standard `Vec`.

A real arena could skip some work that the simulation keeps, such as the drop
of each value. Revisit this if the API gains a parse that returns only
borrowed views, where one owner can release everything at once.

A service that parses long lists of records can choose a faster global
allocator today.
