# UK-07am · local cursor for two interleaved fields

**Keep the [patch](cursor.patch) disabled.** On the mixed-length parse, it beat the rebuild by 1.048× in the paired median but beat the independent shipping build by only 1.008×. The unmodified binaries themselves differed by 3.5%. The patch lost all ten blocks against 94a5e8b8 and eight against C upb v35.1 FASTTABLE.

Ratios are median per-block reference CPU time divided by candidate time. Parentheses count candidate wins in ten balanced blocks on CPU 3.

| Operation | Same-path rebuild | 3d7b081a | 94a5e8b8 | FASTTABLE |
| --- | ---: | ---: | ---: | ---: |
| Mixed 1,024 · parse | 1.048 (7) | 1.008 (6) | 0.952 (0) | 0.935 (2) |
| Mixed 1,024 · parse and scan | 1.010 (6) | 1.012 (7) | 0.972 (0) | 0.952 (0) |
| Mixed 1,024 · parse and edit | 1.025 (8) | 1.009 (8) | 0.951 (0) | 0.920 (0) |
| Alternating 1,024 · parse | 1.030 (7) | 1.036 (7) | 1.002 (5) | 1.172 (9) |
| Alternating 8 · parse | 1.007 (6) | 1.001 (5) | 1.015 (8) | 0.476 (0) |

Controls outside the changed loop also moved. Parsing varied lengths, 32 long records and a single eight-byte field ran at 0.976×, 0.948× and 0.963× the rebuild. Allocation calls and requested bytes matched the rebuild for all 106 operations.

[Disassembly](codegen.txt) shows why the expected reduction in memory traffic did not materialize. The two-field loop moved the caller's position writes to its exits, but LLVM still emitted two stores and two loads of the local position per short record. The function grew from 1,604 to 1,650 bytes. [Tests](checks.txt) covered cursor offsets, malformed input, partial merges and strict-provenance Miri.

[All 106 comparisons](paired.csv) · [5,300 timings](raw.csv) · [530 allocation samples](alloc.csv) · [Replay](REPLAY.md)
