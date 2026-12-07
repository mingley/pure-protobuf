# Reusing dynamic parse tables and retiring replaced schemas

For repeated dynamic parses, keep the `Arc<DescriptorPool>` and the
`Arc<MessageDescriptor>` returned by its `get_message` or `register_message`.
Pass them to `DynamicMessage::parse_with_pool`. A standalone descriptor passed
to `parse_with` compiles a table for each parse. Supplying a different pool
also recompiles the foreign root, although nested resolution can still use
that pool's names. `table::parse_dynamic_table_with` forwards to the same
engine and returns root unknowns separately. The public `table::build_table`
builds dispatch entries for the generic table engine. Dynamic parsing also
uses descriptor ownership, required fields, oneofs and enum snapshots.
[Public example](../../../guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors) · [Dynamic runtime](../../../../src/dynamic.rs) · [Dispatch and unknown handling](../../../../src/table.rs)

The measured change evicts a warmed parse table when `register_message`
replaces its descriptor. A public regression reproduced 63 live retired
descriptors after 64 parses and registrations of one name with all readers
dropped. The corrected registry retained its current descriptor and released
all 63 retired registrations. A cloned pool continues to own its original
registry and tables while the updated copy receives new descriptors.
[Registration and snapshot tests](../../../../tests/dynamic.rs)

## Repeated public calls

These are median process-CPU ns per operation from the corrected source,
using the same descriptor and bytes for each route. Each cell contains 16
measurements. The peer independently decoded, read and edited the same
messages with prost-reflect 0.16.5 and Prost 0.14.6. The peer descriptor
retains its own pool. [prost-reflect release](https://docs.rs/prost-reflect/0.16.5/prost_reflect/) · [Prost release](https://docs.rs/prost/0.14.6/prost/) · [Raw timings](raw/timings.csv.gz)

| Operation | Descriptor only | Owning pool | Foreign pool | prost-reflect |
| --- | ---: | ---: | ---: | ---: |
| Empty, zero wire bytes | 77.50 | 51.28 | 83.62 | 18.38 |
| Empty, one unknown varint | 118.40 | 103.97 | 125.71 | 76.10 |
| 12-byte Person, parse and read name | 502.07 | 311.19 | 521.26 | 303.71 |
| 12-byte Person, parse, edit name and serialize | 608.11 | 418.34 | 606.92 | 730.63 |
| Four dense scalar fields | 409.72 | 269.10 | 410.65 | 254.27 |
| Sparse oneof, extension, packed values and unknown | 576.67 | 457.91 | 577.40 | 554.26 |
| Nested sparse message | 907.58 | 639.49 | 922.63 | 666.58 |

The owning-pool Person read made three heap requests totaling 824 bytes.
The descriptor-only and foreign-pool routes made ten totaling 1,676 bytes.
The peer made three totaling 728 bytes. In a newly registered, single-type
pool, first use retained 620 bytes for Empty, 818 bytes for the dense
descriptor and 968 bytes for Person, including the cache's initial hash
storage. The second parse retained zero additional bytes for each.
[Independent allocator batches](raw/candidate-alloc.csv)

## Replacing an active registration

After warming one registered scalar message, the fixture updated the same
name, parsed it and dropped each returned message. The table reports
cumulative requested bytes minus returned allocation sizes while the pool
remained alive. These are single-threaded system-allocator requests.
Reallocations account for both the old and new sizes.

| Replacements | Additional bytes held by baseline | Additional bytes held after eviction |
| ---: | ---: | ---: |
| 1 | 5,568 | 0 |
| 16 | 89,788 | 0 |
| 256 | 1,438,108 | 0 |
| 1,024 | 5,752,732 | 0 |

The final corrected pool still held 6,462 bytes for the live registration
and registry storage in each batch. The baseline released 5,759,194 bytes
when dropped after 1,024 replacements. The fixed batch still requested and
returned 6,404,096 transient bytes during the 1,024 updates.
[Baseline allocations](raw/base-alloc.csv) · [Eviction allocations](raw/candidate-alloc.csv)

Callers that keep an old descriptor and pass it to the registry updated
**in place** now pay the foreign-descriptor cost. The old Person still
decoded its fields and forwarded its unknown bytes, but read time rose
from 328.96 to 517.63 ns and heap requests rose from three to ten.
This cost rose in all 16 pairs. Keeping the original pool snapshot with the
old handle preserved three requests and 824 bytes per call after another
copy replaced its registration. Supplying that updated copy took ten
requests and 1,676 bytes. The hot parser and field dispatch are unchanged.
[Snapshot control](raw/snapshot-alloc.csv) · [Raw clocks for both source revisions](raw/timings.csv.gz)

## Verification and replay

The locked public consumer exercised exact Person read/edit/encode,
optional presence, root unknowns, cross-peer reparse, sparse packed field
4096, typed extension 103, nested messages, oneof replacement, required
enforcement, and recursion depths 100 and 101. Its split-table control
rejoined root unknowns before comparing exact serialized output. The
repository suites also checked foreign descriptor mutation, copy-on-write,
MessageSet, nested required fields and recursion. The regression failed
on `e756bdd1db8279024507901708d4dd288c5f18c7`.

Two captures cycled eight build/route combinations through every position
and rotated each operation's measurement order. CPU 4 of an AMD EPYC 9V74
ran all clock samples. The first capture recorded two cgroup throttling
events totaling 63.218 ms, the second recorded zero. Release timing and
allocation counting used separate executables. The measurements describe
dynamic reflection on this host. [CPU counters](raw/cgroup.json) · [Source, descriptor and binary fingerprints](metadata.json)

```sh
probe=docs/evidence/reflection-person-20261207/pool-reuse
python3 "$probe/analyze.py" "$probe/raw"
python3 "$probe/analyze.py" "$probe/raw" --clock wall_ns
cargo test --locked -p pbrs --test dynamic --test dynamic_required_merge --test depth
```

To rebuild on Linux, use Rust 1.100.0, protoc 35.1 with its include files
and the dependencies in `consumer.lock` in the Cargo cache. The prepare
step validates both library revisions and the cases outside timing. Select
an available CPU for a new counterbalanced capture.

```sh
probe=docs/evidence/reflection-person-20261207/pool-reuse
work=$(mktemp -d)
python3 "$probe/prepare.py" --repo "$PWD" --work "$work"
python3 "$probe/capture.py" --binaries "$work/bin" --fds "$work/probe/check.fds" --out "$work/raw/timings.csv.gz" --cpu 4
python3 "$probe/analyze.py" "$work/raw"
```
