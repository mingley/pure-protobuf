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
| **C** | C upb as shipped in Google's Rust crate 4.35.1, called from C |
| **Google** | Google's Rust crate with its standard C upb kernel |

**CPU ns** is processor time for one operation, including dropping the
result. **vs Fast** is how many times faster pbrs is than FASTTABLE. It is the
median of ratios taken within each block, so dividing two displayed medians
can give a different answer. Above 1× favors pbrs.

<a id="google-wire-kernel"></a>

## All 310 cases

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/kernel-vs-upb-dark.svg">
  <img src="charts/kernel-vs-upb.svg" width="760" alt="Dot plot of 310 kernel cases against C upb with FASTTABLE. Parsing, writing and copying mostly favor pbrs. Reading through mutable access and editing every part mostly favor C upb.">
</picture>

### Edits of parsed messages

[Before](https://github.com/mingley/pure-protobuf/commit/712e7d9d71a59412ae1f31847a6b698cf37c9b4d) · [pbrs](https://github.com/mingley/pure-protobuf/commit/e692524065f775525cd2b6e164162ff4f250694a) · [Peer versions](../evidence/kernel-lists-20261231/kernel-versions.txt) · [15,500 samples](../evidence/kernel-lists-20261231/kernel.csv.gz) · [Allocation requests](../evidence/kernel-lists-20261231/kernel-alloc.csv)

CPU ns per operation on December 31, 2026, including drop. **Edit** parses,
changes one field and serializes. **Child** changes a field of a child, or
appends to a repeated group. **All** changes every child and list and up to
nine fields. **Tree** reads one nested field after requesting mutable
access. The [study](../evidence/kernel-lists-20261231/) has the
small messages, where C upb leads more cases.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 417.8 | 397.0 | 1,165 | 1,481 | 1,735 | 2.93× |
| GoogleMessage1 proto2 · child | 552.4 | 553.3 | 1,167 | 1,487 | 1,749 | 2.11× |
| GoogleMessage1 proto2 · all | 972.7 | 941.9 | 1,228 | 1,514 | 1,764 | 1.30× |
| GoogleMessage1 proto2 · tree | 497.7 | 499.5 | 506.8 | 754.6 | 927.3 | 1.01× |
| GoogleMessage1 proto3 · edit | 392.3 | 393.7 | 1,184 | 1,518 | 1,758 | 3.01× |
| GoogleMessage1 proto3 · child | 529.9 | 535.0 | 1,180 | 1,514 | 1,759 | 2.20× |
| GoogleMessage1 proto3 · all | 959.7 | 958.6 | 1,232 | 1,554 | 1,802 | 1.29× |
| GoogleMessage1 proto3 · tree | 495.2 | 500.2 | 504.7 | 763.4 | 985.7 | 1.01× |
| GoogleMessage2 · edit | 480.6 | 487.7 | 1,466 | 2,083 | 2,516 | 3.02× |
| GoogleMessage2 · child | 977.8 | 964.4 | 1,494 | 2,130 | 2,652 | 1.55× |
| GoogleMessage2 · all | 2,015 | 1,836 | 1,624 | 2,210 | 2,814 | 0.88× |
| GoogleMessage2 · tree | 705.9 | 685.5 | 588.7 | 1,112 | 1,368 | 0.86× |
| gRPC request · edit | 207.2 | 219.1 | 571.3 | 620.3 | 942.2 | 2.61× |
| gRPC request · child | 316.3 | 321.9 | 575.8 | 631.1 | 997.1 | 1.79× |
| gRPC request · all | 652.5 | 651.4 | 641.6 | 700.9 | 1,116 | 0.98× |
| gRPC request · tree | 186.0 | 183.3 | 298.8 | 372.8 | 592.4 | 1.63× |
| gRPC response · edit | 130.0 | 129.8 | 166.1 | 194.9 | 309.5 | 1.28× |
| gRPC response · child | 205.0 | 213.6 | 163.1 | 194.7 | 306.4 | 0.76× |
| gRPC response · all | 291.8 | 301.4 | 195.3 | 225.5 | 545.0 | 0.65× |
| gRPC response · tree | 93.5 | 94.4 | 85.8 | 109.6 | 179.7 | 0.91× |

pbrs decodes only the parts that a program reads or changes. Types that a
program nearly always changes fully are decoded at once. FASTTABLE still
won seven of ten cases that change every part, one of them by 2%. When a program also forwards
the same type, the choice [cost at most 1.6%](../evidence/kernel-mixed-20261231/#programs-that-forward-and-change-one-message-type)
on one thread. pbrs led FASTTABLE in 279 of 310 cases and Before in 191. The study gives
[the cause of each loss](../evidence/kernel-lists-20261231/#what-c-upb-still-wins).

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

- [What C upb still wins, and why](../evidence/kernel-lists-20261231/#what-c-upb-still-wins)
- [Reproduce these numbers](running.md#google-wire-kernel)
- [How the kernel works](../upb.md)
