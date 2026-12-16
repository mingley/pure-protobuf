# Deep clone and drop instruction counts

Simulated instructions per copy, rounded. Drop includes frees.
The allocator columns repartition the same total across both phases.
They count the outer Rust allocation, reallocation and free calls, including callees.

| Input | Rust | Total | Arena drop | Other | Allocator | Outside allocator |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| unique256 | Prior | 125,427 | 41,369 | 84,058 | 104,467 | 20,960 |
| unique256 | Now | 113,067 | 31,652 | 81,414 | 93,066 | 20,001 |
| unique1024 | Prior | 498,185 | 162,917 | 335,268 | 417,705 | 80,480 |
| unique1024 | Now | 447,471 | 124,580 | 322,890 | 371,214 | 76,257 |
| split1024 | Prior | 456,609 | 153,991 | 302,618 | 379,713 | 76,896 |
| split1024 | Now | 397,029 | 109,860 | 287,168 | 324,868 | 72,161 |
| pairs1024 | Prior | 498,185 | 162,917 | 335,268 | 417,705 | 80,480 |
| pairs1024 | Now | 447,471 | 124,580 | 322,890 | 371,214 | 76,257 |
| same1024 | Prior | 50,990 | 8,730 | 42,261 | 25,545 | 25,445 |
| same1024 | Now | 50,936 | 8,806 | 42,131 | 25,545 | 25,391 |
| labels16 | Prior | 50,969 | 8,730 | 42,240 | 25,545 | 25,424 |
| labels16 | Now | 50,921 | 8,806 | 42,116 | 25,545 | 25,376 |
