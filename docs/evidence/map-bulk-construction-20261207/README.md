# Building generated Rust maps from owned collections

A default generated map can take ownership of a `Vec<(K, V)>` through its setter. For a prebuilt vector of 512 typed entries with 8-byte keys, transferring the vector reduced median CPU per complete message from 17.93 to 12.42 µs and allocator requests from 11 to 3. Both paths cloned an equivalent input, serialized to owned bytes and dropped the result. When the source was a standard Rust HashMap, Prost kept an advantage by assigning it directly to its generated field. [Map guide](../../guides/maps.md) · [Implementation](https://github.com/mingley/pure-protobuf/commit/9990089e1e65b76881e5994411d10c01380d47d8)

For a handler that retains its application HashMap, collecting from borrowed entries avoids cloning the table. The follow-up measures the two ownership contracts, including conversion, encoding and message destruction. [Borrowed and owned sources against Prost](hashmap-stages.md)

## Whole-operation costs

Each row uses 512 unique string keys. A fresh process ran all routes on the same prepared input, rotating the route order across six blocks. The timed operation clones that input, performs the conversion or collection required by the public API, builds the message and returns owned serialized bytes. The source key length is in bytes. Values are eight-byte strings. The native append route moves each pair with `Map::push_entry`. The transfer route collects an application map or vector into typed entries, or directly consumes an existing typed vector. The generated outputs cross-decode with Prost and have equal wire length across routes in each fixture.

| Source | Key bytes | pbrs checked insert, µs | pbrs append, µs | pbrs vector transfer, µs | Prost, µs | Allocations and requested bytes, append → transfer |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Standard HashMap | 8 | 707.08 | 44.92 | 44.04 | 34.32 | 1,035 / 167,624 → 1,028 / 118,856 |
| Standard HashMap | 96 | 770.68 | 50.26 | 46.03 | 34.77 | 1,035 / 257,736 → 1,028 / 208,968 |
| Standard vector of pairs | 8 | 705.83 | 50.80 | 44.54 | 45.98 | 1,035 / 142,008 → 1,028 / 93,240 |
| Standard vector of pairs | 96 | 715.53 | 43.08 | 40.09 | 53.88 | 1,035 / 232,120 → 1,028 / 183,352 |
| Native typed vector | 8 | 669.32 | 17.93 | 12.42 | — | 11 / 158,392 → 3 / 60,472 |
| Native typed vector | 96 | 690.79 | 29.85 | 23.12 | — | 523 / 252,600 → 515 / 154,680 |

Prost assigned the standard HashMap directly and collected the standard vector into its HashMap. The native typed vector already contains pbrs values. Timing its transfer to pbrs provides a same-runtime ownership comparison. The standard-vector, 8-byte-key transfer beat append in three of six paired processes. The median paired reduction was 1.4%. Both native typed-vector cases beat append in every process. A vector with excess capacity keeps its allocation while a nonempty map owns it. A three-entry control retained the original pointer to 1,024 slots of 96 bytes each. Empty vectors normalize to the ordinary empty map.

The report includes all 88 import fixture/route rows at 1, 8, 64 and 512 entries, including Prost’s allocations. Counts from both four and eight measured operations agree exactly per operation. The no-import control had a byte-identical 330,189-byte ELF `.text` section before and after adding the conversion. The complete import comparison executable, which exercises all three source types, contained 339,277 bytes of `.text`. [Consumer](adoption.rs) · [Raw observations](adoption.csv.gz) · [Build and section hashes](host.json)

## Two held bulk-insertion experiments

The first prototype built a temporary sorted vector of key positions for large, known-length `copy_from` inputs. It appended a strictly increasing prefix directly and used the temporary index after a duplicate or inversion. The refinement checked the first 32 entries to preserve ordinary replacement for low-cardinality inputs. Both left the persistent map representation intact. The public Vec transfer above ships independently of these prototypes. [First patch](position-index.patch) · [Refined patch](sampled-index.patch)

| Generated operation | Baseline, µs | First trial, µs | Refined baseline, µs | Refined trial, µs |
| --- | ---: | ---: | ---: | ---: |
| Bulk copy 512 ascending short keys and encode | 583.14 | 21.06 | 578.48 | 22.49 |
| Bulk copy 512 shuffled short keys and encode | 565.99 | 88.06 | 568.58 | 88.73 |
| Bulk copy 512 updates to eight keys and encode | 19.81 | 30.37 | 19.31 | 19.24 |
| Individually insert 512 ascending short keys and encode | 567.13 | 603.57 | 569.47 | 642.94 |

The refined shuffled case made five extra allocator requests and requested 7,936 extra bytes. Its ascending individual-insert control slowed in all six pairs, even though this caller uses the existing insertion path. The consumer’s `.text` increased from 330,189 to 332,653 bytes in the first trial and 346,749 bytes in the refinement. An interrupted source iterator and a caught key-comparison panic left the expected processed prefix in the refined fixture, and subsequent lookup, removal and replacement worked. These resource and timing regressions kept both experiments out of the runtime. [Timing and allocation samples](cpu-alloc.csv.gz) · [Refined samples](refined-cpu-alloc.csv.gz) · [Exact trial sources and process schedules](trial-sources.tar.gz)

The scoped instruction control used Callgrind 3.24.0 with collection toggled inside the named operation loop. Two fresh N-to-2N pairs ran the same baseline executable for each of eight fixture shapes and two adapters, with the full comparison repeated. All pbrs same-binary instruction slopes matched exactly. The maximum difference for default Prost in either direction was 0.422%. The refined 64-key ascending bulk control changed by 0.002% in simulated instructions while taking 10.3% more paired CPU time. Instruction counts and elapsed process CPU measure different costs. The previously failing whole-process SB-31 matrix still requires separate qualification. [Scoped instructions](window-instructions.csv.gz) · [Refined instructions](refined-window-instructions.csv.gz) · [Registered whole-process gate](../sb-31.md)

## Reproduce

The original consumers used Rust 1.100.0, Prost 0.14.4, optimized code, thin LTO and one codegen unit. Rustc linked the local release dependency artifacts. Both generated native and Prost modules came from the pinned `codec_cases.proto` fixture. All runs were local to logical CPU 3 on one shared AMD EPYC 9V74. The import and refined captures recorded zero additional cgroup throttles. The first private trial recorded one totaling 1,248 µs. Independent-host qualification remains open. [Generated input hashes](../owned-map-keys-20261207/host.json) · [Complete host record](host.json)

Audit the captured data from the repository root. The default report prints all Vec import rows. The `--trials` option also displays the private trials, their controls and the earlier HashMap handoff screen.

```sh
python3 -B docs/evidence/map-bulk-construction-20261207/report.py
python3 -B docs/evidence/map-bulk-construction-20261207/report.py --trials
```

To rebuild the consumers with Cargo, select an unused directory and a Linux CPU. The script uses cached locked dependencies. Add `--include-trials` to compile the held variants and run the panic control. Add `--measure` to repeat the Vec import capture. Cargo rebuilds or different linker layouts can change timing.

```sh
python3 -B docs/evidence/map-bulk-construction-20261207/replay.py --cpu 3 /tmp/map-import-replay
```
