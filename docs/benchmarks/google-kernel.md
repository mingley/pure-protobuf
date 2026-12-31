# Google kernel: full results

Google's official Rust code generator can run on different kernels. The
kernel stores and decodes the messages. `pbrs` includes an experimental one
written in Rust. This page compares it with upb, Google's C kernel. For the
short version, see [results at a glance](README.md#google-kernel-vs-c-upb).

**On this page:** [Terms](#terms) · [Edits of parsed messages](#edits-of-parsed-messages) · [Previous comparison](#previous-comparison)

## Terms

| Column | What it runs |
| --- | --- |
| **pbrs** | Google's generated code on the pbrs kernel |
| **Before** | The same code on the previous pbrs kernel in that study |
| **Fast**, or FASTTABLE | C upb v35.1 called from C, built with its optional table-driven fast parser |
| **Best C** | The best of five C upb builds for that case: the two others in this table and 35.1, 36.2 and `main` built with clang 22 |
| **C** | C upb as shipped in Google's Rust crate 4.35.1, called from C |
| **Google** | Google's Rust crate with its standard C upb kernel |

**CPU ns** is processor time for one operation, including dropping the
result. **vs Fast** and **vs best C** are how many times faster pbrs is than that build. It is the
median of ratios taken within each block, so dividing two displayed medians
can give a different answer. Above 1× favors pbrs.

<a id="google-wire-kernel"></a>

## All 310 cases

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/kernel-vs-upb-dark.svg">
  <img src="charts/kernel-vs-upb.svg" width="760" alt="Dot plot of 310 kernel cases against the best C upb build. Parsing, writing and copying mostly favor pbrs. Reading through mutable access and editing every part mostly favor C upb.">
</picture>

### Edits of parsed messages

[pbrs](https://github.com/mingley/pure-protobuf/commit/1d393aafc8e8b846b9e611b6cb38f0fab93bcaa0) · [Peer versions](../evidence/kernel-newer-upb-20261231/kernel-versions.txt) · [30,380 samples](../evidence/kernel-newer-upb-20261231/kernel.csv.gz) · [Allocation requests](../evidence/kernel-newer-upb-20261231/kernel-alloc.csv)

CPU ns per operation on December 31, 2026, including drop. **Edit** parses,
changes one field and serializes. **Child** changes a field of a child, or
appends to a repeated group. **All** changes every child and list and up to
nine fields. **Tree** reads one nested field after requesting mutable
access. The [study](../evidence/kernel-newer-upb-20261231/) has the small
messages, where C upb leads more cases, and work on
[1,000 different messages](../evidence/kernel-newer-upb-20261231/#a-thousand-different-messages).

| Work | pbrs | Fast | Best C | Build | Google | vs best C |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| GoogleMessage1 proto2 · edit | 631.6 | 1,727 | 1,563 | 35.1 clang | 2,294 | 2.48× |
| GoogleMessage1 proto2 · child | 787.4 | 1,696 | 1,557 | 35.1 clang | 2,298 | 1.98× |
| GoogleMessage1 proto2 · all | 1,484 | 1,709 | 1,549 | 35.1 clang | 2,293 | 1.04× |
| GoogleMessage1 proto2 · tree | 721.4 | 710.5 | 580.4 | 35.1 clang | 1,139 | 0.80× |
| GoogleMessage1 proto3 · edit | 616.8 | 1,654 | 1,515 | 35.1 clang | 2,156 | 2.45× |
| GoogleMessage1 proto3 · child | 789.5 | 1,662 | 1,525 | 35.1 clang | 2,170 | 1.93× |
| GoogleMessage1 proto3 · all | 1,546 | 1,701 | 1,529 | 35.1 clang | 2,246 | 0.99× |
| GoogleMessage1 proto3 · tree | 1,518 | 1,575 | 1,379 | 35.1 clang | 2,614 | 0.91× |
| GoogleMessage2 · edit | 672.0 | 2,153 | 2,038 | 35.1 clang | 3,197 | 3.05× |
| GoogleMessage2 · child | 1,279 | 2,217 | 2,095 | 36.2 clang | 3,387 | 1.63× |
| GoogleMessage2 · all | 3,036 | 2,326 | 2,192 | 36.2 clang | 3,928 | 0.75× |
| GoogleMessage2 · tree | 956.3 | 914.9 | 847.3 | 35.1 clang | 1,724 | 0.89× |
| gRPC request · edit | 326.8 | 879.0 | 622.1 | main clang | 1,316 | 1.91× |
| gRPC request · child | 476.1 | 892.7 | 628.3 | main clang | 1,415 | 1.32× |
| gRPC request · all | 1,003 | 967.2 | 693.7 | main clang | 1,546 | 0.70× |
| gRPC request · tree | 275.6 | 490.0 | 357.9 | main clang | 858.0 | 1.30× |
| gRPC response · edit | 211.9 | 262.0 | 208.1 | 36.2 clang | 457.4 | 0.98× |
| gRPC response · child | 346.1 | 263.0 | 210.1 | 36.2 clang | 478.8 | 0.61× |
| gRPC response · all | 478.2 | 290.4 | 237.5 | 36.2 clang | 800.0 | 0.49× |
| gRPC response · tree | 139.9 | 134.3 | 96.1 | main clang | 265.9 | 0.70× |

pbrs decodes only the parts that a program reads or changes. Types that a
program nearly always changes fully are decoded at once. The best C build
still won nine of ten cases that change every part, one of them by 1%. When a program also forwards
the same type, the choice [cost at most 1.6%](../evidence/kernel-mixed-20261231/#programs-that-forward-and-change-one-message-type)
on one thread. pbrs led the best C build in 238 of 310 cases and FASTTABLE in 270.
The study lists [what C upb still wins](../evidence/kernel-newer-upb-20261231/#what-c-upb-still-wins).
The [study before it](../evidence/kernel-short-20261231/) compares this kernel with its previous version.

### Previous comparison

The following tables use an earlier revision from December 19.

[Before](https://github.com/mingley/pure-protobuf/commit/94a5e8b813bac9bb33f4ffdcc0e353599e367a85) · [pbrs](https://github.com/mingley/pure-protobuf/commit/3d7b081a2875b8d0c5a945ed710df6961032a6d3) · [Peer versions](../evidence/upload-20261219/kernel-versions.txt) · [14,000 samples](../evidence/upload-20261219/kernel.csv.gz) · [Allocation requests](../evidence/upload-20261219/kernel-alloc.csv)

CPU ns per operation, including drop. **Fast** is C upb v35.1 with
FASTTABLE. **C** uses the upb sources shipped in Google Rust 4.35.1.
**Google** uses the Rust bindings with upb. All builds validate the same
fixture. The experimental kernel can defer mutable storage and share
immutable data across clones. C upb deep-copies the payloads.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Empty message · scan | 13.8 | 14.8 | 3.5 | 3.7 | 31.4 | 0.24× |
| Singular eight-byte field · scan | 10.8 | 12.0 | 4.9 | 5.4 | 32.3 | 0.41× |
| One value · scan | 12.8 | 13.2 | 5.9 | 5.9 | 38.3 | 0.45× |
| One value · first edit | 155.4 | 153.9 | 44.1 | 43.6 | 104.6 | 0.29× |
| Empty strings · scan | 905.9 | 331.1 | 607.6 | 618.8 | 7,219 | 1.84× |
| 16 distinct labels · scan | 2,416 | 2,021 | 2,312 | 2,598 | 7,262 | 1.14× |
| Mixed widths · scan | 2,793 | 2,651 | 2,614 | 2,783 | 8,479 | 0.99× |
| Distinct · parse | 515.1 | 550.6 | 5,032 | 9,552 | 14,942 | 9.33× |
| Distinct · scan | 2,114 | 1,478 | 2,358 | 2,607 | 7,463 | 1.62× |
| Distinct · parse and scan | 2,610 | 1,991 | 7,434 | 12,141 | 22,358 | 3.76× |
| Distinct · clone | 19.5 | 19.2 | 7,857 | 5,987 | 16,460 | 404.35× |
| Distinct · first edit | 1,095 | 1,084 | 5,085 | 9,591 | 15,306 | 4.73× |
| Alternating · parse | 19,740 | 20,235 | 23,085 | 28,895 | 39,278 | 1.14× |
| Alternating · scan | 4,525 | 3,459 | 4,734 | 5,177 | 14,399 | 1.36× |
| Alternating · encode | 559.8 | 554.0 | 9,519 | 9,565 | 11,668 | 16.75× |
| Mixed lengths · parse | 18,890 | 20,420 | 18,971 | 27,570 | 38,683 | 0.92× |
| Mixed lengths · scan | 5,763 | 5,468 | 5,448 | 5,849 | 18,771 | 1.01× |
| Mixed lengths · parse and scan | 25,551 | 27,159 | 24,538 | 34,629 | 57,235 | 0.90× |
| Mixed lengths · encode | 8,202 | 8,671 | 10,178 | 10,262 | 12,853 | 1.20× |
| Small gRPC request · read one field after parse | 50.1 | 49.8 | 40.7 | 40.1 | 82.8 | 0.81× |
| Small gRPC response · read one field after parse | 63.8 | 64.1 | 57.8 | 53.6 | 113.7 | 0.91× |
| GoogleMessage2 · parse | 422.3 | 422.0 | 613.1 | 1,113 | 1,520 | 1.46× |
| GoogleMessage2 · forward | 455.1 | 461.3 | 1,652 | 2,134 | 2,730 | 3.54× |

Distinct uses 1,024 eight-byte strings. Alternating and mixed lengths
interleave 1,024 byte strings and 1,024 UTF-8 strings. Mutable access
constructs an editable tree. A first edit also replaces a byte string.
Requested bytes exclude retained backing storage.

| Won by pbrs | Cases | vs Before | vs Fast | vs C | vs Google |
| --- | ---: | ---: | ---: | ---: | ---: |
| Arrays · parse | 22 | 13 | 19 | 20 | 21 |
| Scan | 22 | 17 | 15 | 17 | 22 |
| Parse and scan | 22 | 19 | 16 | 18 | 22 |
| Clone | 22 | 14 | 22 | 22 | 22 |
| Clone and scan | 22 | 18 | 21 | 22 | 22 |
| First edit | 18 | 9 | 13 | 14 | 15 |
| Encode | 22 | 19 | 22 | 22 | 22 |
| Mixed records · parse | 10 | 7 | 10 | 10 | 10 |
| Parse and read one field | 10 | 3 | 8 | 8 | 10 |
| Parse and compare editable messages | 10 | 9 | 3 | 3 | 10 |
| Parse and compare views | 10 | 5 | 10 | 10 | 10 |
| Parse and request mutation | 10 | 9 | 0 | 0 | 1 |
| Clone | 10 | 9 | 10 | 10 | 10 |
| Clone and read one field | 10 | 7 | 10 | 10 | 10 |
| Clone and compare editable messages | 10 | 5 | 6 | 8 | 10 |
| Clone and compare views | 10 | 4 | 10 | 10 | 10 |
| Clone and request mutation | 10 | 6 | 3 | 5 | 10 |
| Encode | 10 | 2 | 10 | 10 | 10 |
| Encode an editable message | 10 | 5 | 10 | 10 | 10 |
| Parse and forward | 10 | 4 | 10 | 10 | 10 |
| **All operations** | **280** | **184** | **228** | **239** | **267** |

The new iterators keep fixed strides separate from variable ranges.
The [first comparison](../evidence/upload-20261219/kernel-first.csv.gz)
still lost every mixed-width scan to Before. Making the indexed getter
available for inlining helped those scans. Distinct strings reached
1.43× Before and 1.62× FASTTABLE. The mixed-length scan gained 6.9%
over Before, but parsing the same input lost all ten blocks. Parsing
and scanning it together reached 0.94× Before and 0.90× FASTTABLE.

Only 176 of 280 cases reached 1.5× against all three Google builds by
paired median. Thirteen cases fell below 0.95× Before. Nine lost all ten
blocks, including scans of an empty message and a single eight-byte
field. Skipping merge bookkeeping when opening a verified message for
edits helped nine of ten mixed records. FASTTABLE won all ten.
[Live allocations](../evidence/upload-20261219/README.md#live-allocations)
matched Before at parse, mutable access and drop.

[Print all 280 comparisons](running.md#print-the-december-19-kernel-tables).

Storage changes that did not pay off are in
[experiments](experiments.md#google-kernel).

## Next steps

- [What C upb still wins, and why](../evidence/kernel-newer-upb-20261231/#what-c-upb-still-wins)
- [Reproduce these numbers](running.md#google-wire-kernel)
- [How the kernel works](../upb.md)
