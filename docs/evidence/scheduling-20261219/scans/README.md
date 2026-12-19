# UK-07an · Empty and short repeated field scans

The [inline patch](second/inline-header.patch) was tested independently from the [empty variant](candidate.patch). Both used 81f6bf09 as their baseline. The inline patch recognizes an empty verified inline frame before lookup and keeps the field index at the same offset in all three storage variants.

The [14-block comparison](repeat-paired.csv) reports median paired CPU time of each reference divided by the candidate. Parentheses count candidate wins.

| Operation | 81f6bf09 rebuild | 3d7b081a | 94a5e8b8 | C upb FASTTABLE |
| --- | ---: | ---: | ---: | ---: |
| Empty scan | 1.476 (14) | 1.448 (14) | 1.342 (14) | 0.339 (0) |
| Empty parse and scan | 1.417 (13) | 1.335 (14) | 1.360 (13) | 1.320 (13) |
| Empty encode | 1.001 (9) | 1.000 (7) | 1.108 (13) | 10.307 (14) |
| One element scan | 1.063 (11) | 1.043 (11) | 1.006 (8) | 0.467 (0) |
| Four element scan | 1.040 (13) | 1.042 (11) | 1.223 (14) | 0.974 (2) |
| Single eight-byte field scan | 1.029 (10) | 1.041 (11) | 0.945 (2) | 0.401 (0) |
| 1,024 unique elements scan | 0.996 (6) | 0.992 (6) | 1.435 (14) | 1.526 (14) |
| 1,024 sentinel elements scan | 0.979 (4) | 0.981 (5) | 1.503 (14) | 1.562 (14) |
| 1,024 UTF-8 labels scan | 0.998 (6) | 0.990 (5) | 1.201 (13) | 1.135 (13) |
| 32 long elements scan | 1.000 (7) | 0.994 (5) | 0.966 (4) | 0.899 (0) |

FASTTABLE still wins eight scans. It skips a null array directly. The Rust getters retain root and storage checks. Against the rebuild, sentinel parse ran at 0.957×, four-element encode at 0.969× and long-element parse at 0.982×. All 106 allocation checks matched. The owner, repeated view and iterator stayed at 64, 32 and 40 bytes on x86-64.

The [first patch](candidate.patch) sped up empty scans more but reduced empty encode to 0.875×. [Moving the empty variant last](second/empty-last.patch) retained the indirect jump in `State::verified`. The inline version restored direct branches. The [iterator alternatives](patches/) slowed UTF-8 scans to 0.803–0.809×. See the [optimized instructions](codegen.txt), [first tests](checks.txt), [alternative tests](second/checks.txt) and [replay](REPLAY.md).

## Full kernel comparison

**Keep the inline patch disabled.** The [ten-block run](full/raw.csv.gz)
at 7ed36147 compared 280 operations with 7d65afde, direct C upb,
C upb FASTTABLE and Google Rust. All [allocation counts](full/alloc.csv)
and requested bytes matched the previous kernel. [Live bytes](full/held.csv)
also matched after parsing, materialization and drop. The candidate led the
previous kernel in 137 cases, FASTTABLE in 229, direct C in 238 and
Google Rust in 267. It lost to the previous kernel by more than 5% in
31 cases, and lost every block in 17. All ten mixed-record clones and
nine of ten mutable parses had lower paired medians.

| Case | Operation | Candidate vs 7d65afde | Block wins |
| --- | --- | ---: | ---: |
| Empty | Scan | 1.472× | 10/10 |
| Empty | Parse and scan | 1.356× | 9/10 |
| 1,024 UTF-8 labels | Clone and scan | 1.150× | 10/10 |
| 1,024 alternating fields per list | Parse | 0.888× | 0/10 |
| Single eight-byte field | Clone | 0.878× | 0/10 |
| Small gRPC response | Clone | 0.843× | 0/10 |
| Typical gRPC request | Clone and compare views | 0.824× | 0/10 |

The [patch](second/inline-header.patch) applied to 7d65afde reproduces
the measured tree. The [versions](full/versions.txt) pin the source
and compilers. Use the [five-way build](../../../benchmarks/running.md#google-wire-kernel)
with this patched checkout and 7d65afde as the second argument to
`bench/kernel.sh`. Print every row with the following command from the
repository root.

```sh
python3 -B bench/tables.py kernel docs/evidence/scheduling-20261219/scans/full/raw.csv.gz --cases
```

## Empty field marker

The [marker trial](empty/marker.patch) puts the first unused field index
in an empty frame during verification. Tables with 65,535 or more fields
fall back to ordinary lookup. [Boundary checks](empty/width-test.patch)
covered 65,534, 65,535 and 65,536 fields. The 27 generated tests include
editing empty values and materializing a clone.

**Keep it disabled.** [5bc5540a](empty/versions.txt) improved the empty
scan in all ten blocks, from 15.3 to 10.1 ns, still behind FASTTABLE at
3.5 ns. Empty parse and scan improved 1.281×. Interleaved parse and first
edit lost all ten blocks at 0.949× and 0.945×. Eight-element encode fell
to 0.923×. Seven cases fell below 0.95× 7d65afde.

The [complete run](empty/raw.csv.gz) led 7d65afde in 146 of 280 cases,
direct C in 238, FASTTABLE in 226 and Google Rust in 267. FASTTABLE
won nine scans. All [allocation checks](empty/alloc.csv) and [live byte counts](empty/held.csv) matched 7d65afde.
After the 7,500 batch samples, a missing `records.pb` stopped setup for
the mixed records. Restoring the fixture and restarting that group
reproduced both initial allocation rows. The remaining 6,500 timing
samples used the original binaries and the driver's original group seed.

See the [summary](empty/tables.md). Apply the marker patch to 7d65afde
and use the same five-way build above. Run the width test separately
with `cargo test --locked -p pbrs --no-default-features --lib -- empty_frame_never_looks`
after applying its test patch. Print every measured row from this checkout with
`python3 -B bench/tables.py kernel docs/evidence/scheduling-20261219/scans/empty/raw.csv.gz --cases`.
