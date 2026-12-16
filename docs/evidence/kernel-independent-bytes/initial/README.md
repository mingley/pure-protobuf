# Why we changed the first clone implementation

[078ddfe](https://github.com/mingley/pure-protobuf/commit/078ddfec504e7eb8f1eba3c1fd9989773fe048f9)
copied a repeated payload once per source header in the first 64 slots.
It used a 256-byte table of indices to look up later aliases. The
1,024-value cycling clone took 4.37 µs vs 36.21 µs before. It reached
1.5× C upb in only 27 of 48 comparisons.

[Full results](table.md) · [Longer controls](longer.md) · [Final study](../README.md)

The second clean build exposed a regression on packed scalar clones.
With 256 fixed64 values, the earlier Rust / trial CPU ratios were 1.015×
on CPU 2 and 0.796× on CPU 1. The [larger batches](longer.md) on
the second build reproduced the loss at 0.792× and 0.783× against
the identical baseline launches. Cloning 1,024 empty values also cost
more CPU. These observations do not establish why the two builds differed.

The follow-up checks scalar tags in groups, recognizes the shared
empty header and stores a pair of pointers per lookup bucket. The
[main table](../table.md) compares it to the same original baseline.
The pilot stays separate from the target counts.

From the repository root, run the two commands below. To rebuild
this pilot use `export PILOT=1` for the [rebuild](../README.md#rebuild-the-comparison)
in a fresh output directory.

```bash
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-independent-bytes/initial
python3 -B "$d/table.py" "$p"
python3 -B "$d/longer.py" "$p"
```
