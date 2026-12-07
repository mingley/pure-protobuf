# Out-of-line map finalization in the Google-generated Rust kernel

**Disposition: keep the shipping decoder.** Moving map finalization behind an explicit empty-list check and a non-inlined helper reduced the x86-64 `parse_into` symbol from 1,331 to 224 bytes. Its stack reservation fell from 232 to 40 bytes. The generated six-scalar parse and all-getter caller saw no repeatable CPU gain. [Assembly excerpts](assembly.txt)

| Operation | First stock/candidate | Reversed stock/candidate |
| --- | ---: | ---: |
| Construct and drop a six-field message | 1.028× | 1.033× |
| Parse empty wire and drop | 1.027× | 1.033× |
| Parse six scalars, read ID and drop | 1.004× | 0.994× |
| Same six scalars, read all six and drop | 0.994× | 0.993× |
| Nested child | 0.988× | 0.988× |
| String map entry | 1.003× | 0.995× |
| Two packed int64s | 1.020× | 1.018× |

Each entry is the median paired process CPU ratio. Above 1 favors the candidate. Construction never calls the edited decoder, so its 3% shift also limits attribution of small changes in other rows. In the reversed capture the six-field ID-only operation took 163.87 ns stock, 163.86 ns candidate and 86.31 ns for direct C/upb. The all-getter caller took 164.04 ns stock, 166.45 ns candidate and 65.11 ns for generated C++. These are distinct public operations. The complete reports include field 64, a wide oneof, sparse field 4095, half-block ratios, wins and ranges.

Construction alone incurred all four measured allocation requests totaling 310 bytes in each pbrs build. They stayed constant through full parse and drop. C/upb requested 360 bytes once. The independent counted runs used 256 and 512 iterations. Each capture had zero additional cgroup throttles. Measurements used CPU 2 on one AMD EPYC 9V74 with Rust 1.100.0 and protoc 35.1. All four stock binaries matched the shipping arm of the earlier borrowed-fields experiment by SHA-256. [Build records](builds.json)

The candidate passed 187 library tests, 48 kernel integration tests and library Clippy with warnings denied. An additional generated-caller check covers partial merge after duplicate map keys and a malformed trailing tag, followed by a successful overwrite. [Map merge guard](map-merge-guard.rs)

A separate experiment could compare strict `parse` with `parse_dont_enforce_required` on identical six-field payloads and getters. The strict initialization walk visits every descriptor, including optional scalars. The current captures used strict parsing.

## Reproduce

Run from this directory. The checked-in report, build, capture and peer preparation tools are in the [borrowed-fields evidence](https://github.com/mingley/pure-protobuf/tree/3c86a3d78bef8e9ffedd9012045aa7c24d258be4/docs/evidence/kernel-upb-lifecycle-20261207/borrowed-fields).

~~~sh
sha256sum -c SHA256SUMS
tar -xzf observations.tar.gz
python3 ../borrowed-fields/report.py first second
~~~

For fresh captures, prepare the two Google peers as described in that evidence. Set `REPO`, `STOCK` and `CANDIDATE` to checkouts of `3c86a3d78bef8e9ffedd9012045aa7c24d258be4`, and set `STAGES`, `CPP` and `OUT` to the prepared lifecycle probe, C++ peer and empty output paths. The archived patch is the exact experimental delta.

~~~sh
export CARGO_NET_OFFLINE=true
gzip -dc candidate.patch.gz | git -C "$CANDIDATE" apply -
for arm in stock candidate; do
    case "$arm" in stock) source="$STOCK";; candidate) source="$CANDIDATE";; esac
    python3 ../borrowed-fields/build.py --repo "$REPO" --crate "$source" --stage-probe "$STAGES" --cpp-runtime "$CPP" --output "$OUT" --arm "$arm"
done
python3 ../borrowed-fields/capture.py --bin-dir "$OUT/bin" --cpp-libs "$CPP/gen:$CPP/sysroot/lib" --cpu 2 --output "$OUT/first"
python3 ../borrowed-fields/capture.py --repeat --bin-dir "$OUT/bin" --cpp-libs "$CPP/gen:$CPP/sysroot/lib" --cpu 2 --output "$OUT/second"
python3 ../borrowed-fields/report.py "$OUT/first" "$OUT/second"
~~~

To exercise the partial-merge guard, use a binary crate with `protobuf = { package = "pbrs", path = "<candidate crate root>" }` and `map-merge-guard.rs` as its `src/main.rs`. Run `GOOGLE_CASES_RS="$STAGES/src/cases.rs" cargo run --offline --release`.
