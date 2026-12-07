# Fusing the second occurrence with first-child materialization

Keep the default singular-child merge unchanged. The experiment decoded the retained first occurrence into a local child, merged the second occurrence into it and installed the result in the existing memo cell. A guard exposed partial state on errors and unwinding. The ten-byte borrowed duplicate took 91.03 ns in the shipping generator, 100.09 ns in the experiment and 28.98 ns in Prost. The two eight-block comparisons increased CPU by 8.9% and 9.7%. A complete parse and read took 96.96/104.98/30.23 ns. [Archived experiment](experiment.patch)

The staged unread merge also regressed, from 40.10 to 50.42 ns on slice input and from 62.12 to 75.55 ns on shared input. Merging a previously read or mutated child saved roughly one nanosecond. Complete shared parse was mixed at 116.12 and 116.61 ns. All 30 native heap-count controls were unchanged, including the two requests / 120 bytes during the borrowed duplicate and zero requests during the staged merge. Re-linking the unchanged Prost arm moved some unrelated Envelope operations by as much as 26%. Small differences between the two builds are sensitive to code placement. Neither eight-block capture recorded cgroup throttling. [Raw CPU, wall, wire, checksums and allocation observations](observations.tsv.gz) · [Host counters](host.json)

The generated consumer checked unread, read and mutated fields, malformed partial merges, unknown survival and different transient bytes versus retained backing supplied to the public merge method. A large retained descendant exposed 32,774 shared bytes after a second occurrence. The existing generated suite passed recursion, required fields, oneof/group/map fields, clone and concurrent getters. The candidate runtime compiled for the alloc-only target. [Ownership control](ownership.rs) · [Stage and partial-error controls](../driver.patch)

Applications that can choose eager storage for an individual field have a separately measured option with different forwarding costs. [Shipping boxed field profile](../boxed-profile/README.md)

The existing report prints all 30 controls from the archive. A fresh run uses the baseline, compiler and peer pins recorded for the shipping profile, followed by a separate build with the two-file experiment in scratch:

```sh
proof=docs/evidence/native-self-parse-20261207
lane="$proof/second-occurrence"
python3 "$proof/report.py" --data "$lane/fused-merge/observations.tsv.gz"
scratch=$(mktemp -d)
python3 "$lane/boxed-profile/build.py" "$scratch" --repo "$PWD" --also-rejected
python3 "$lane/fused-merge/capture.py" "$scratch" "$scratch/fused.tsv.gz" --cpu 4
python3 "$proof/report.py" --data "$scratch/fused.tsv.gz"
cargo +1.100.0 check --manifest-path "$scratch/source/Cargo.toml" --lib --locked --offline \
  --no-default-features --features alloc-only --target thumbv7em-none-eabi
```
