# Should generated string maps share a writer?

**Keep the current writer.** Sharing one loop reduced code size on both
links. Checking the two string lengths together helped larger maps.
A message with just one header still took more instructions. Both
patches missed the regression limit on that common case.

To check the saved results from the repository root, run

```sh
python3 -B docs/evidence/string-map-output-20261214/maps.py
```

## The cost of the first header

These are instructions per checked second write into a reused vector.
The first three columns after the input are pbrs. Prost's count for
the sixteen-header shared case was 5,574.968 on one link and 5,575
on the other. The table rounds to whole instructions.

| Input and header count | Current | Shared loop | Shared loop with short lengths | Prost |
| --- | ---: | ---: | ---: | ---: |
| Shared, 0 | 504 | 499 | 499 | 1,311 |
| Shared, 1 | [670](base/sharereuse1.svg) | [687](outline/sharereuse1.svg) | [677](short/sharereuse1.svg) | 1,599 |
| Shared, 4 | 1,138 | 1,134 | 1,094 | 2,391 |
| Shared, 16 | [3,010](base/sharereuse16.svg) | [2,922](outline/sharereuse16.svg) | [2,762](short/sharereuse16.svg) | 5,575 |
| Borrowed, 0 | 530 | 526 | 526 | 1,621 |
| Borrowed, 1 | 696 | 714 | 704 | 1,909 |
| Borrowed, 4 | 1,164 | 1,161 | 1,121 | 2,701 |
| Borrowed, 16 | 3,036 | 2,949 | 2,789 | 5,885 |
| Shared, 1 at field 16 | 667 | 690 | 680 | 1,609 |
| Shared, 16 at field 16 | 3,037 | 2,970 | 2,810 | 5,780 |

For the shared field-8 message, adding the first header cost 166
instructions with the current generator and 178 with the short-length
trial. Each additional header through sixteen cost 156 and 139
respectively. The trial saved 8.24% with sixteen headers but added
1.04% with one. At field 16 the single-header increase was 1.95%.
Five packed copies of 300 alone stayed at 156 instructions with reuse
and 298 with a fresh buffer. The two peers and both patches matched
on allocation calls and requested bytes across all cases.

The shared loop removed 1,810 bytes of generated Rust across five
call sites. Each timing executable retained two of those message
writers. The executable code section shrank by 1,664 bytes for the
plain loop and by 960 bytes for the short-length variant. File size,
instruction count and elapsed time measure different things. The work
checks stopped both trials before timing, tail or full conformance
runs. See the [earlier public timings](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-output-cost-20261214/README.md)
for a different fixture. This experiment cannot establish a 3× speedup.

**Next experiment.** Keep one entry in the generated caller and share
the loop only for larger maps. Measure the cost of that branch on zero,
one and two entries before repeating the larger cases. Include 127-
and 128-byte strings to exercise the fallback, and check code size
again. Preserve explicit empty fields, repeated keys and ordered maps.

## What did the write include?

The [Rust fixture](maps.rs.inc) recreates a generated `Rpc32` with
a method, path, user, nested metadata, packed IDs, tags, headers and
extra bytes. The header keys are `k00` through `k15`. The values
are `value` or 121 copies of `x`. The benchmark writes every message
once before measuring its second write. It measures the public
`encode` into a cleared, preallocated vector (`reuse`) or `serialize`
into a new vector (`fresh`), including drop of the new vector.
The Prost 0.14.4 calls are `encode` and `encode_to_vec` respectively.
Both get the same input bytes. Preparation, parsing and correctness
checks are outside the measured loop.

- `share` uses a shared `Bytes` input with IDs 1–8 and 128. `borrow`
  takes a slice with IDs 1–16. Compare each to its own control.
- `high` moves headers from field 8 to field 16, which also moves them
  past the field-9 payload in wire order. It checks a two-byte tag.
- `long` moves the **entry** from 12 to 128 bytes. Both strings still
  have one-byte lengths. The fallback for strings of 128 bytes or more
  has correctness coverage only.
- `wide` uses five packed copies of 300, with every other field absent.
  The final number counts headers in every other case.

The generator reads stored pairs directly. For these distinct keys
pbrs preserves input order. Both outputs must decode to the expected
Prost message. Comparing encoded bytes alone would reject valid map
orders. Neither trial changes size computation, [ordered maps](../../../src/tree_map.rs)
or the [decision on default entries](../../decisions/map-entry-wire-parity.md).

The six targets are shared and borrowed `reuse` with one, four and
sixteen short entries at field 8. Every target on both links must save
at least 2% in instructions or allocations, with no regression above
1% on any of the 26 cases. All targets had zero allocations to
start with. The [development rule](../../plan/world-class/README.md#scoreboard)
is a first check. A runtime change also needs paired timing and
compatibility gates.

## Reproduce in a scratch directory

Start at the repository root with `e149ba3d84318c38626c8dc6f9aef7669f4a2a7d`
in Git history. Use Linux with Rust 1.100.0, `protoc` 35.1, Valgrind
3.24.0, GNU binutils and sed, Bash and Python 3. This run used an
AMD EPYC 9V74 virtual machine. The [preparation script](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-repeat-int32-20261214/build.sh)
builds a pinned copy of the consumer. [build.sh](build.sh) adds the
second schema, replaces the benchmark body in that copy and builds
the release and allocation variants of each link. Only apply the
[shared loop](outline.patch) and [short lengths](short.patch) patches
inside this temporary copy.

```bash
set -e
study="$PWD/docs/evidence/string-map-output-20261214"
work=$(mktemp -d)
(
    cd "$work"
    bash "$study/../packed-repeat-int32-20261214/build.sh" old
    for label in base outline short; do
        if [[ $label != base ]]; then
            (cd src && git apply "$study/$label.patch")
        fi
        bash "$study/build.sh" "$label"
        bash "$study/profile.sh" "$label"
        (cd "$label/old" && bash "$study/stacks.sh")
        if [[ $label != base ]]; then
            (cd src && git apply -R "$study/$label.patch")
        fi
    done
    python3 -B "$study/maps.py" --results .
)
```

The [collector](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-field-group-20261214/collect.py) records
500 and 1,000 iterations per case on each link. Subtract the two
Callgrind `Ir` totals and divide by 500. Allocation requests and
requested bytes come from a separate executable. The [report](results.py)
checks the binary identities and row sets, requires both allocation
totals to double and compares each link to the corresponding baseline.
`old` and `new` are two separately linked executables with the same
source in each build. Each `size.txt` records the generated Rust file's
byte count and SHA-256 followed by both timing executables' `.text`
sizes. These totals include the rest of the fixture.

Run the [generated output tests](../../../tests/proof/codec_benchmark/README.md#check-a-map-edit-against-prost)
on the repository schema. To test either patch, apply it to a
disposable checkout containing the tests, run the same commands there
and reverse it before trying the other patch.
