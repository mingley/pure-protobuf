# Choosing eager storage for one generated child

For a field whose children are usually merged or read immediately, pbrs already lets the application select eager storage at code generation. On a ten-byte message containing two occurrences of the same scalar child, setting `boxed=.cases.Node.child` lowered borrowed-slice parse CPU from 87.81 to 36.07 ns. Prost used 26.59 ns. With a depth-eight chain where the application only read the parent, the default used less CPU and less memory. The field selector uses the protobuf package and field name. [Schema](../../../../../proto/codec_cases.proto) · [Configuration guide](../../../../guides/codegen.md#box-selected-nested-fields)

| Complete operation | Default pbrs, ns | Boxed child, ns | Prost 0.14.4, ns | Heap requests / bytes, default → boxed |
| --- | ---: | ---: | ---: | --- |
| Parse duplicate from slice | 87.81 | 36.07 | 26.59 | 2 / 120 → 1 / 32 |
| Parse duplicate from slice, read both values | 92.69 | 37.66 | 26.72 | 2 / 120 → 1 / 32 |
| Parse duplicate from shared Bytes, read both values | 116.52 | 79.04 | 38.02 | 1 / 88 → 1 / 32 |
| Parse empty but present shared child, drop | 55.24 | 64.20 | 17.51 | 1 / 88 → 1 / 32 |
| Parse depth eight from slice, read parent only | 94.78 | 150.35 | 119.14 | 2 / 136 → 7 / 224 |
| Parse depth eight from slice, read all eight values | 377.47 | 152.18 | 118.78 | 8 / 664 → 7 / 224 |
| Parse depth eight from shared Bytes, read parent only | 110.18 | 279.30 | 142.83 | 1 / 88 → 7 / 224 |
| Parse depth eight from shared Bytes, read all eight values | 425.45 | 278.95 | 145.56 | 7 / 616 → 7 / 224 |

Merging the second occurrence into an unread child took 41.06/11.22/10.13 ns for slice input (default/boxed/Prost). All three requested zero additional allocations during this stage. With shared input, merging into an already-read child went the other way at 26.37/35.82/16.29 ns. Preparing and ultimately dropping the staged messages happens outside that merge timer. The complete parse rows include message destruction. Every flat, empty, single-child, duplicate, depth-eight, read/mutated merge and forwarding observation is retained. [Measurements](observations.tsv.gz) · [Consumer](consumer.rs)

## Forwarding an unread child

A segmented output sink accepted both copied slices and shared frames. On a 32,778-byte shared message with an untouched child, the default forwarded 32,774 bytes directly from the original allocation. The eager child produced identical output and copied those bytes. Parse plus encode took 136.27 versus 1,540.30 ns and requested 4 allocations / 264 bytes versus 9 / 65,922 bytes. With a second occurrence modifying the parent of the retained descendant, the corresponding times were 230.39 and 1,520.09 ns. The control checks the exact serialized output and that the retained segment points into the input allocation. The large child carries an unknown length-delimited field. Prost dropped it when re-encoding, so the equal-output comparison here covers the two pbrs layouts.

Both layouts checked presence, typed values, valid cross-reads through Prost, nested malformed input, and the partially modified child and original unknown field after a failed public merge. The companion generated consumers cover oneofs, required fields, imports, recursion limits and eighteen selected-field placements. [Existing selector checks](../../../../../tests/proof/codegen_parity/README.md)

The ordinary slice and Bytes entry points provide matching bytes and backing. For callers of the low-level generated `merge_inner` method, a deliberately different backing exposed a layout-dependent result. With child value 4 in the slice and 9 in the backing, the default lazy getter read 9 and the eager getter read 4. Using one authoritative input avoids this ambiguity. [Low-level control](distinct_backing.rs)

## Reproduction

The comparison uses the production generator at `ed631498399144cceff581e0c3112f9faa493771`, protoc 35.1, Rust 1.100.0 and a locked native/Prost consumer. The two unmodified profiles and the Prost peer share one executable. On an AMD EPYC 9V74 Linux host, each of two captures ran all six backend permutations on CPU 4. The second reversed their order. Each totals 18,000 parses per case and backend per block, 4,500 staged merges and 225 large forwards. Table entries are medians of twelve process-CPU values. Both timing captures recorded zero cgroup throttling events. The allocator ran in a separate instrumented executable at two iteration counts. It counts successful heap requests including reallocations at the new size. Measurements cover a warm single-threaded generated consumer. The direct kernel, gRPC transport and multi-threaded server are separate workloads. [Host counters](host.json) · [Build and hashes](build.py)

To inspect all absolute times, paired changes and heap counts using Python alone, run:

```sh
proof=docs/evidence/native-self-parse-20261207/second-occurrence/boxed-profile
python3 "$proof/report.py" "$proof/observations.tsv.gz"
```

A fresh local run requires Rust 1.100.0, protoc 35.1, the locked Cargo dependencies already cached, and Linux `taskset`. Select an available CPU on your host:

```sh
scratch=$(mktemp -d)
python3 "$proof/build.py" "$scratch" --repo "$PWD"
python3 "$proof/capture.py" "$scratch/bin" "$scratch/boxed.tsv.gz" --cpu 4
python3 "$proof/report.py" "$scratch/boxed.tsv.gz"
```

The build verifies both generated-source hashes and runs the semantic and selector checks. Pass `--inputs-only` for the cheaper generator-only checks. These commands run on demand.
