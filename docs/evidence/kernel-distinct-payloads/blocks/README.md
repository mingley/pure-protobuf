# Why the common copy path changed again

[Trial efc1988](https://github.com/mingley/pure-protobuf/commit/efc198837a48df358d7072909093d16247aeda10)
kept the long runs in pinned nodes and fixed growth on transfer.
It also made ordinary eight-value blocks more expensive. On the
32-value cycle, the [main comparisons](table.md) showed prior / trial
CPU ratios of 0.964× for parse and 0.940× for clone. The [longer
controls](longer.md) gave 0.961× and 0.964×. Both used glibc.
Simulated instructions grew 2.68% for parse and 3.16% for clone.

The [final build](../README.md) constructs each block directly.
Compare each build with its own earlier Rust control. Keep this
superseded trial outside the current tables.

[Additional allocator](allocator.md) · [Instruction profiles](profile/README.md)

Use the [same replay commands](../README.md#replay-the-saved-results)
with the following paths to inspect this trial.

```bash
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-distinct-payloads
r="$p/blocks"
python3 -B "$d/verify.py" "$r"
python3 -B "$d/check_ownership.py" "$r/ownership"
python3 -B "$p/memory.py" "$r"
python3 -B "$d/table.py" "$r" | diff -u "$r/table.md" -
python3 -B "$d/longer.py" "$r" | diff -u "$r/longer.md" -
python3 -B "$p/allocator.py" "$r" | diff -u "$r/allocator.md" -
python3 -B "$p/costs.py" "$r/profile" | diff -u "$r/profile/README.md" -
```

For a new build use [this wrapper](replay.sh) and [fusion probe](fused.sh)
in place of the two scripts with the same names in the parent directory.
