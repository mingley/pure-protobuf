# Field lookup in the Google-generated Rust wire decoder

On a 68-field schema, eight wire occurrences of singular field 64 took 282.52 ns with the candidate versus 502.29 ns with the previous Rust kernel on the same typed public parse/read/drop call. Direct Google C/upb took 126.26 ns and generated Google C++ took 139.19 ns. A oneof replacement plus repeated scalar took 330.64 ns with the candidate versus 443.09 ns with stock. Google C/upb and C++ took 101.54 ns and 85.65 ns respectively. Six ordinary scalars still requested four allocations totaling 310 bytes, and their CPU result was near parity. [Matched public consumers](probe.rs) · [Direct C/upb](wide-peer.c) · [Generated C++ consumer](wide-peer.cc)

Both measured arms used one private source tree based on `ef55ff1be55fdbbb393ad89d677a1741c4ecb466` and the same Cargo dependency path. The raw table source identified in `builds.json` produced the CPU binaries. The patch adds the regression test and proof comment to the measured logic. The [integrated runtime](https://github.com/mingley/pure-protobuf/commit/84b0ccdd7fd6f263f21dd187406d1af096624ada) revised only that comment for clarity about a cursor already beyond the requested field. A separate clean replay of the archived patch rebuilt all four ordinary/shuffled Rust executables, both allocator meters and the C/C++ controls. All allocator rows reproduced exactly.

The ordinary message decoder remembers how many consecutive field numbers it has verified, starting at field 1. It resolves a previously verified number by index. At the first irregular entry it continues searching in declaration order, preserving the first match in manually assembled tables with gaps or duplicates. Numbers beyond the possible dense range use a linear suffix search. Each nested decode starts its own cursor. Group decoding retains its existing lookup. The valid nonzero tag and cursor bounds are documented in the source. [Runtime patch and exhaustive lookup test](candidate.patch.gz)

| Strict generated Rust operation | Ordinary link, paired stock / candidate CPU, first / repeat | Independent link with shuffled text sections, first / repeat |
| --- | ---: | ---: |
| Eight occurrences of late field 64, typed ID and final scalar | 1.755× / 1.794× | 1.831× / 1.802× |
| Wide oneof replacement and repeated scalar | 1.319× / 1.332× | 1.107× / 1.085× |
| ID then a single field 64 | 1.018× / 1.020× | 1.013× / 0.994× |
| Single field 64 then ID | 1.011× / 1.004× | 0.986× / 0.992× |
| Wide unknown field after ID | 1.029× / 1.037× | 1.062× / 1.063× |
| Sparse three-field table, high field 4095 | 1.048× / 1.006× | 0.962× / 0.978× |
| Six ascending scalar fields | 1.002× / 1.000× | 0.987× / 1.029× |
| Same six fields shuffled | 0.995× / 0.976× | 0.989× / 0.990× |
| Unknown field before six scalars | 0.991× / 0.991× | 0.997× / 0.971× |

The largest gains held on both links in both runs. The alternate-link sparse loss and shuffled short-message results remain part of the comparison. A trial that bypassed cursor tracking on tables with fewer than eight fields gave 0.983× / 0.988× for sparse on that link and 0.960× / 0.967× for a single late field. The candidate omits that bypass. The report also includes empty, required, map, repeated-tag and ID-only controls. All 14 allocator cells agreed across both implementations, including 4 / 1,364 B for field 64 repetitions and 7 / 1,532 B for the oneof. C++ and wide C/upb allocation counts were outside this screen. [Raw CPU samples](cpu.csv.gz) · [Allocation samples](alloc.csv.gz)

The two warm captures used 12 pairs of fresh processes per link and shape, rotated order, 1,024 warm-ups and 64,000 measured calls. The repeat reversed the arm ordering. Cold samples timed the first parse/read/drop including initial descriptor publication in 64 fresh process pairs. Cold paired medians were 0.984× on late-field repetitions, 1.068× on the oneof and 1.036× on six scalars. Cold observations varied substantially. In a separate rotation with both Google peers, the repeat-field pair was 1.794× stock/candidate; the six-scalar pair was 0.990×. Rust timed an indirect operation and checked the typed digest; C/upb used a fresh arena and pre-resolved field descriptors; C++ constructed an owned generated message and used `ParseFromArray`. All ran on CPU 2 of one AMD EPYC 9V74 machine. [Build identities, input checksums and cgroup counters](builds.json)

All 127 release-mode kernel-only library tests passed, including 1,296 four-field descriptor patterns, each initialized at every valid prefix length and tested against seven legal field numbers. The generated consumer also checked manually supplied unsorted and duplicate tables, invalid tags, strict/partial required fields, and forwarding of unknown fields. Release Clippy passed with warnings denied. The official 35.1 Rust testee with this kernel passed its required run through Edition 2023 with 2,834 successes and 2,796 binary/JSON-suite skips. It skipped all 909 text cases. With recommended cases enforced it exposed the same invalid-UTF-8 string-extension failure as the pinned official Rust/upb testee. [Runner identities and outcomes](conformance.json) · [Official testee scope and Google peer](../../kernel-google-conformance-20261207/README.md)

## Replay

Run `sha256sum -c SHA256SUMS && python3 summary.py` here to verify the saved data and print per-cell ratios. To rebuild, supply Linux with Rust/Cargo 1.100.0, protoc 35.1, an offline Cargo cache, the pinned C/upb archive, and the existing Google C++ SDK from the [C++ replay](../cpp/README.md).

~~~sh
bash replay.sh /path/to/pure-protobuf /tmp/dense-prefix /path/to/protobuf-4.35.1-release/libupb /path/to/liblibupb.a /path/to/cpp-sdk
python3 measure.py /tmp/dense-prefix --cpu 2 --study warm --repeat 0 > first.csv
python3 measure.py /tmp/dense-prefix --cpu 2 --study warm --repeat 1 > repeat.csv
python3 measure.py /tmp/dense-prefix --cpu 2 --study cold > cold.csv
python3 measure.py /tmp/dense-prefix --cpu 2 --study peers --cpp-root /path/to/cpp-sdk > peers.csv
python3 measure.py /tmp/dense-prefix --cpu 2 --study alloc > alloc.csv
~~~
