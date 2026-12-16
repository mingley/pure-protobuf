# How much do unknown JSON field names cost?

**PK-16d · December 16, 2026 · held experiment.** The trial made 16
ignored fields cheaper. A valid escaped name took more CPU on repeated
checks. The [public results](../../benchmarks/README.md#reflection)
keep the previous implementation.

## Where the time went

With a warm descriptor pool, we read a complete `grpc.testing.SimpleRequest`
and dropped the owned result. The input contained one known integer and
16 unknown integers. In the [baseline profile](before.svg),
`MessageDescriptor::field_by_name` and its callees accounted for 5,041,419
of 10,737,057 instructions over 256 reads, about 47%. The
[trial profile](after.svg) recorded 811,094 instructions in that path.
Allocation counts and requested bytes matched across the 89 reads,
89 standalone parses and seven descriptor lookup controls.

The [patch](candidate.patch) checks the first byte against the largest
keys in both sorted indexes after two misses. For a plain name past both
indexes, an exact or ASCII-lowercase lookup must miss. A bracketed or
qualified name can still resolve to a shorter spelling. The reader keeps
the existing duplicate checks after unescaping. This test favors the
shortcut because the ignored names sort after all declared fields.
Measure interior misses and large extension tables before reconsidering it.

## Complete reads

CPU ns per message, median over the six process orders. All three
implementations produced identical wire bytes on these inputs. The
right column counts allocation requests in the same implementation order.

| JSON input | pbrs | Trial | prost-reflect 0.16.5 | Requests |
| --- | ---: | ---: | ---: | ---: |
| 16 ignored integers | 2,710 | 1,717 | 1,378 | 39 / 39 / 18 |
| 16 ignored, escaped keys in reverse order | 2,954 | 2,040 | 1,567 | 41 / 41 / 20 |
| Escaped known field | 223 | 234 | 196 | 6 / 6 / 4 |

[All inputs](data.json.gz) · [Duplicate baseline](recheck.json.gz) ·
[Focused checks](controls.json.gz)

The 89 inputs came from [PK-16c](../reflection-json-keys/README.md).
Only the 76 successful reads with matching output enter peer comparisons.
The two Rust builds used identical descriptors, duplicate rules and
`serde_json` features. The prost-reflect build used a separate feature
graph. Every native result matched under both default and insertion-ordered
JSON maps. The [conformance summary](conformance.json) records all 6,540
cases passing three times on the patched tree.

## Why we held it

Across six complete input orders, `FieldNameEscaped` cost 9.69% and
7.84% more CPU than the two runs of the same baseline binary. The
[initial focused check](forward.json.gz) rotated cases but supplied
the timing mode twice, so the harness read each rotation forward.
The slowdown was 6.61% and 6.09%.

We [corrected the argument order](controls.py) for this study and
checked the actual key sequence before accepting a sample. In 18
blocks alternating forward and reverse order, the slowdown repeated
at 8.16% and 7.79%. Standalone JSON parsing of that input varied by
1.35% and 2.09%. The 16-unknown read improved by about 35% in all
three checks. The escaped-name loss warrants a separate profile.
These readings do not isolate a cause.

## Replay

The [base](https://github.com/mingley/pure-protobuf/commit/574b01d915c824591d25639a51a794d9dba575d5)
and SHA-256 of the patched `src/json.rs` identify the two readers.
The marked working-tree change in the conformance summary is exactly
the candidate patch. We used Rust 1.100.0, protoc 35.1, Valgrind 3.24.0,
Linux x86-64 and CPU 0 on a shared AMD EPYC 9V74.

```sh
d=docs/evidence/reflection-json-misses
python3 -B "$d/check.py"
out=$(mktemp -d)
bash "$d/replay.sh" "$out/study" --check
```

For a new measurement, omit `--check`, select a quiet core with `CPU`
and use a new output directory. To verify conformance, apply the patch
in a separate checkout of the base and run `bash scripts/conformance.sh`.
