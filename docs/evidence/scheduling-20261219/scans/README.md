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
