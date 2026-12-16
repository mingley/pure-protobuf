# Should empty messages defer slot allocation?

**Keep the current allocator.** On [`1929fd8`](https://github.com/mingley/pure-protobuf/commit/1929fd847c050c42f748677f891c5dd6c2a7dc73)
the [trial](empty.patch) halved allocation requests for an empty root but
cost **3.3% more instructions** for one scalar. Every profiled nonempty
input used more instructions. The trial stays out of the runtime.

| Google-generated Batch parse and drop | Current instructions | Trial instructions | Heap requests |
| --- | ---: | ---: | ---: |
| Empty | 1,159.6 | 733.3 | 4 → 2 |
| Scalar | 1,329.5 | 1,373.5 | 4 → 4 |
| One fixed32 | 2,080.4 | 2,125.4 | 7 → 7 |
| Mixed, 256 of each fixed type and booleans | 20,654.8 | 20,707.8 | 25 → 25 |

The [probe](../read.rs) uses `Batch::parse` on [Google's generated
bindings](../../kernel-packed/packed.proto). Delaying the field and presence
vectors until a nonempty decode or a field write cut empty requested bytes
from 378 to 208. All other inputs had identical allocation counts and
requested bytes. A caller inspecting the raw root would see empty vectors
before the first write. Preserve that compatibility boundary in future
experiments. Look for savings in root storage that also help nonempty
messages.

[All 72 wire and heap cases](results.tsv) · [Direct C upb comparisons](../../../benchmarks/README.md#google-wire-kernel)

The [script](screen.sh) checks canonical round trips and sizes before
counting. It also runs [a proto2 application](root.rs) for missing required
fields, defaults, oneofs, a high field number, clone, copy, take, unknown
fields and partial merges. Heap counts include reallocations. They average
four parses. Guest instruction counts average eight calls inside
`record_window` with Valgrind 3.24. Dashes mean unprofiled. No C peer,
wall time or broader conformance claim is part of this screening run.

Run from the repository root using Linux x86-64, Rust 1.100.0, protoc 35.1,
Python 3.12, Valgrind and cached locked packages. The trial applies only in a
fresh temporary directory. Compare its printed `results.tsv` with this
directory's file on the same toolchain and host.

```bash
bash docs/evidence/kernel-packed-decode/empty-root/screen.sh
```
