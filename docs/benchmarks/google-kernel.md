# Google kernel: full results

Google's official Rust code generator can run on different kernels. The
kernel stores and decodes the messages. `pbrs` includes an experimental one
written in Rust. This page compares it with upb, Google's C kernel. For the
short version, see [results at a glance](README.md#google-kernel-vs-c-upb).

**On this page:** [Terms](#terms) · [Newest C upb](#newest-c-upb) · [Fixed kernel](#the-optional-fixed-kernel) · [Edits of parsed messages](#edits-of-parsed-messages) · [Previous comparison](#previous-comparison)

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

The first section compares with four C upb builds. **vs best C** uses the one
that does best against pbrs in that case. The older sections use FASTTABLE
v35.1 built with gcc.

<a id="google-wire-kernel"></a>

## All 310 cases

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/kernel-vs-upb-dark.svg">
  <img src="charts/kernel-vs-upb.svg" width="760" alt="Dot plot of 310 kernel cases against the best of four C upb builds. Parsing, writing and copying mostly favor pbrs. Scanning lists, reading through mutable access and editing every part mostly favor C upb.">
</picture>

### Newest C upb

[pbrs](https://github.com/mingley/pure-protobuf/commit/f40fb40ecea93acfe1211bc74f133b79b8ffd876) · [Versions](../evidence/kernel-peers-20261231/kernel-versions.txt) · [30,380 samples](../evidence/kernel-peers-20261231/kernel.csv.gz) · [Allocation requests](../evidence/kernel-peers-20261231/kernel-alloc.csv)

| C upb build | Compiler | pbrs leads |
| --- | --- | ---: |
| 35.1, the earlier peer | gcc 13.3 | 273 of 310 |
| 35.1 | clang 22.1, LTO | 259 |
| 36.2 | clang 22.1, LTO | 256 |
| main, December 31 | clang 22.1, LTO | 254 |
| **Best of these four, per case** | | **250** |
| Same, plus main with a reused memory block | clang 22.1, LTO | 234 |

CPU ns per operation on December 31, 2026, including drop. The columns 35.1,
36.2 and main are C upb built with clang 22 and LTO.

| Work | pbrs | 35.1 gcc | 35.1 | 36.2 | main | Google | vs best C |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 692.4 | 1,973 | 1,866 | 2,055 | 2,138 | 2,880 | 2.67× |
| GoogleMessage1 proto2 · child | 906.0 | 1,981 | 1,888 | 2,045 | 2,125 | 2,884 | 2.08× |
| GoogleMessage1 proto2 · all | 1,908 | 2,185 | 2,047 | 2,207 | 2,304 | 3,142 | 1.07× |
| GoogleMessage1 proto2 · tree | 574.9 | 518.0 | 542.2 | 659.8 | 685.8 | 1,061 | 0.94× |
| GoogleMessage1 proto3 · edit | 494.9 | 1,578 | 1,388 | 1,613 | 1,532 | 2,212 | 2.78× |
| GoogleMessage1 proto3 · child | 976.1 | 2,240 | 2,087 | 2,167 | 2,271 | 3,149 | 2.13× |
| GoogleMessage1 proto3 · all | 1,882 | 2,183 | 1,946 | 2,020 | 2,155 | 3,120 | 1.05× |
| GoogleMessage1 proto3 · tree | 882.0 | 867.3 | 775.5 | 903.4 | 964.8 | 1,553 | 0.88× |
| GoogleMessage2 · edit | 585.1 | 1,968 | 2,233 | 2,203 | 1,812 | 3,670 | 3.23× |
| GoogleMessage2 · child | 1,032 | 1,844 | 1,796 | 1,833 | 1,797 | 3,219 | 1.75× |
| GoogleMessage2 · all | 2,197 | 1,897 | 1,914 | 1,907 | 1,889 | 3,423 | 0.83× |
| GoogleMessage2 · tree | 1,083 | 1,054 | 970.4 | 1,009 | 1,086 | 2,175 | 0.90× |
| gRPC request · edit | 251.4 | 682.3 | 629.3 | 623.2 | 488.6 | 1,145 | 1.95× |
| gRPC request · child | 370.3 | 697.7 | 654.4 | 590.3 | 501.8 | 1,247 | 1.35× |
| gRPC request · all | 1,280 | 1,258 | 1,086 | 989.5 | 881.8 | 2,059 | 0.69× |
| gRPC request · tree | 305.9 | 531.8 | 463.7 | 443.5 | 373.4 | 871.6 | 1.22× |
| gRPC response · edit | 150.7 | 199.3 | 178.1 | 174.1 | 170.9 | 368.5 | 1.12× |
| gRPC response · child | 241.7 | 201.0 | 182.2 | 177.7 | 173.6 | 372.3 | 0.71× |
| gRPC response · all | 387.6 | 232.1 | 213.2 | 198.4 | 223.7 | 683.8 | 0.52× |
| gRPC response · tree | 181.4 | 168.0 | 145.7 | 127.2 | 124.5 | 309.2 | 0.69× |

[Another study](../evidence/kernel-newer-upb-20261231/) covers 1,000 different messages, building a
reply and memory. The [main one](../evidence/kernel-peers-20261231/) has the small messages and
[every case that C upb wins](../evidence/kernel-peers-20261231/#what-c-upb-still-wins).

### The optional fixed kernel

The [`fixed-kernel` feature](../upb.md#try-the-next-kernel) turns on a second kernel, which leads the best of these C
builds in 290 of 310 cases. In the same run the default kernel led 239. It
changes every part of a message 1.3 to 2.9 times as fast as the best C build.
The default kernel holds less memory for messages that nobody changes, and is
faster when a tiny message is read once.
See [the study](../evidence/kernel-tiny-20270101/).

### Edits of parsed messages

[Before](https://github.com/mingley/pure-protobuf/commit/8121e57706cb5c24ec36ed27f2b728676845eca5) · [pbrs](https://github.com/mingley/pure-protobuf/commit/5c7fd4764ed32f8be7963b1db7ddcb70bcb5feca) · [Peer versions](../evidence/kernel-short-20261231/kernel-versions.txt) · [15,500 samples](../evidence/kernel-short-20261231/kernel.csv.gz) · [Allocation requests](../evidence/kernel-short-20261231/kernel-alloc.csv)

CPU ns per operation on December 31, 2026, including drop. **Edit** parses,
changes one field and serializes. **Child** changes a field of a child, or
appends to a repeated group. This section shows what the last kernel change
did, against the older C upb v35.1 build. **All** changes every child and list and up to
nine fields. **Tree** reads one nested field after requesting mutable
access. The [study](../evidence/kernel-short-20261231/) has the
small messages, where C upb leads more cases. The machine changed speed during
the run, so trust the ratios over the times.

| Work | Before | pbrs | Fast | C | Google | vs Before | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 543.5 | 486.1 | 1,448 | 1,828 | 2,171 | 1.12× | 2.92× |
| GoogleMessage1 proto2 · child | 1,068 | 875.6 | 1,940 | 2,365 | 2,887 | 1.19× | 2.23× |
| GoogleMessage1 proto2 · all | 1,580 | 1,549 | 1,839 | 2,083 | 2,530 | 1.02× | 1.19× |
| GoogleMessage1 proto2 · tree | 1,001 | 920.5 | 927.3 | 1,290 | 1,603 | 1.09× | 1.01× |
| GoogleMessage1 proto3 · edit | 528.8 | 483.3 | 1,422 | 1,827 | 2,104 | 1.07× | 2.90× |
| GoogleMessage1 proto3 · child | 536.6 | 466.9 | 1,105 | 1,409 | 1,643 | 1.15× | 2.35× |
| GoogleMessage1 proto3 · all | 1,748 | 1,600 | 2,002 | 2,437 | 2,827 | 1.04× | 1.22× |
| GoogleMessage1 proto3 · tree | 657.1 | 585.1 | 606.9 | 907.6 | 1,174 | 1.12× | 1.05× |
| GoogleMessage2 · edit | 941.5 | 819.1 | 2,681 | 3,419 | 4,524 | 1.14× | 3.24× |
| GoogleMessage2 · child | 1,771 | 1,548 | 2,798 | 3,577 | 4,646 | 1.16× | 1.80× |
| GoogleMessage2 · all | 3,556 | 3,543 | 3,041 | 3,879 | 5,055 | 1.01× | 0.86× |
| GoogleMessage2 · tree | 1,234 | 1,056 | 1,049 | 1,732 | 2,218 | 1.15× | 1.00× |
| gRPC request · edit | 216.8 | 202.4 | 572.6 | 600.1 | 960.1 | 1.07× | 2.74× |
| gRPC request · child | 393.4 | 364.8 | 670.3 | 729.8 | 1,181 | 1.09× | 1.87× |
| gRPC request · all | 777.8 | 809.5 | 746.7 | 787.9 | 1,236 | 0.96× | 1.00× |
| gRPC request · tree | 380.2 | 365.4 | 618.1 | 635.3 | 987.9 | 1.03× | 1.69× |
| gRPC response · edit | 151.9 | 149.6 | 198.5 | 231.3 | 371.1 | 1.01× | 1.32× |
| gRPC response · child | 251.3 | 237.8 | 193.8 | 232.5 | 363.5 | 1.06× | 0.82× |
| gRPC response · all | 356.6 | 354.8 | 232.6 | 266.6 | 648.5 | 1.01× | 0.66× |
| gRPC response · tree | 90.7 | 91.0 | 83.3 | 104.9 | 171.0 | 1.00× | 0.91× |

pbrs decodes only the parts that a program reads or changes. Types that a
program nearly always changes fully are decoded at once. FASTTABLE still
won seven of ten cases that change every part, one of them by less than 1%. When a program also forwards
the same type, the choice [cost at most 1.6%](../evidence/kernel-mixed-20261231/#programs-that-forward-and-change-one-message-type)
on one thread. pbrs led FASTTABLE in 278 of 310 cases and Before in 205. The study gives
[the cause of each loss](../evidence/kernel-short-20261231/#what-c-upb-still-wins).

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

- [What C upb still wins, and why](../evidence/kernel-peers-20261231/#what-c-upb-still-wins)
- [Reproduce these numbers](running.md#google-wire-kernel)
- [How the kernel works](../upb.md)
