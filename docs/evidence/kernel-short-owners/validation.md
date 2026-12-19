# Allocation checks and limits

For each input and allocator the [screen](screen.py) launches separate
instrumented processes. It removes inherited `LD_PRELOAD` and
`MALLOC_CONF`. The jemalloc arm then preloads the library below.
Debian packages were `libc6 2.41-12+deb13u3` and `libjemalloc2 5.3.0-3`.
These are the SHA-256 digests on the test host.

```text
fa430b8f298f817a266046af84a77533185ad6fc4406c7d3787b5a0a0c207826  /usr/lib/x86_64-linux-gnu/libc.so.6
51952ffe97354b56197c9b765582023d435cfbe1930b0c03b778bdb5faa1fff5  /usr/lib/x86_64-linux-gnu/libjemalloc.so.2
```

Each trace contains 51 inputs × 8 stages × 4 roles × 2 allocators.
All six metrics matched the identical repeat at every stage. For a given
role, request counts, cumulative requested bytes, live requested bytes
and their high-water marks matched across allocators. Usable sizes
differed for every role on some inputs. The library hashes and size
differences corroborate the allocator selection. There was no per-process
trace of dynamic symbol resolution. All 3,264 raw rows for the bounded
and header-counting runs matched byte for byte.

The [Rust meter](heap.rs) counts successful requests on one fresh
worker thread. It samples the previous size before a resize or free.
The [C callback](peer-owners.c) counts blocks obtained from the arena
allocator and requires all of them to be released. The source inputs,
replacement message and table initialization sit outside both traces.
Both sample `malloc_usable_size` only on live blocks. For the final
post-drop state all Rust roles retain one 288-byte spare until worker
exit, 296 usable bytes on glibc and 320 on jemalloc. C retains zero.

The lifetime trace drops the original donor before recloning. The CPU
loop keeps the prepared messages alive, including the first clone when
measuring reclone. Neither observation yields an isolated cost for each
allocation. There is no process-wide peak RSS, peak stack, internal
allocator-transient or second-host measurement. Miri covers generated
Rust ownership and transfer. It excludes the meters and C code. The
fixtures omit clusters just below or above the edit-density cutoff,
32-bit builds and synthetic 4 GiB payload totals.

## Check the saved counters

Run from the repository root with Python 3.11 or later.

```bash
d=docs/evidence/kernel-short-owners
PYTHONPATH="$d" python3 -B - "$d" <<'PY'
from pathlib import Path
import sys
from report import STAGES, memory
root = Path(sys.argv[1])
assert (root / "bounded/heap.csv.gz").read_bytes() == (root / "prefilter/heap.csv.gz").read_bytes()
for path in (root, root / "bounded", root / "prefilter"):
    heap = memory(path)
    for (kind, case, mode), rows in heap.items():
        for stage in STAGES:
            assert rows["base", stage] == rows["repeat", stage]
        for role in ("base", "compact", "upb"):
            end = rows[role, "drop"]
            expected = (0, 0) if role == "upb" else (288, 296 if kind == "glibc" else 320)
            assert (end["live"], end["usable"]) == expected
            peer = heap["jemalloc", case, mode]
            for stage in STAGES:
                for metric in ("calls", "requested", "live", "peak"):
                    assert rows[role, stage][metric] == peer[role, stage][metric]
PY
```
