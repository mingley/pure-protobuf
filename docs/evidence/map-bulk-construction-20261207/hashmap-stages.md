# Converting an application HashMap to a generated message

A handler with a borrowed `HashMap<String, String>` can collect borrowed strings directly into pbrs field storage. For 512 short entries this took 19.31 µs and three allocator requests per complete message. Cloning the table before consuming it took 43.23 µs and 1,028 requests. Prost cloned the same input directly into its generated field in 35.67 µs and 1,026 requests. All three paths serialized and dropped the message and output. The difference comes from how the application supplies the field. [Map guide](../../guides/maps.md) · [Measured runtime](https://github.com/mingley/pure-protobuf/commit/ef55ff1be55fdbbb393ad89d677a1741c4ecb466)

## Which side owns the strings?

Each cell shows median process CPU in µs. Borrowed pbrs uses `.iter().map(|(k, v)| (k.as_str().into(), v.as_str().into()))`, collects the typed Vec and passes it to the generated setter. The next pbrs column clones the input, then consumes it. Borrowed Prost directly assigns the clone. The last two columns start with equivalent, already-owned input prepared outside the timed operation. Both consume it, including its destruction. HashMap assembly by the upstream producer is outside every case.

| Entries | Key / value bytes | Wire bytes | pbrs borrowed | pbrs clone then consume | Prost borrowed | pbrs already owned | Prost already owned |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 8 / 8 | 0 | 0.021 | 0.026 | 0.017 | 0.034 | 0.028 |
| 1 | 8 / 8 | 22 | 0.090 | 0.116 | **0.073** | 0.104 | **0.068** |
| 8 | 8 / 8 | 176 | 0.329 | 0.486 | 0.341 | 0.386 | **0.257** |
| 64 | 8 / 8 | 1,408 | **2.45** | 5.45 | 4.39 | 3.87 | **2.80** |
| 512 | 8 / 8 | 11,264 | **19.31** | 43.23 | 35.67 | 33.66 | **24.30** |
| 512 | 96 / 8 | 56,320 | **27.54** | 41.95 | 34.70 | 32.52 | **25.27** |
| 512 | 96 / 96 | 101,888 | 36.20 | 44.94 | 37.38 | 34.23 | **29.66** |
| 64 | 23 / 23 | 3,328 | **2.44** | 5.37 | 4.45 | 3.76 | **2.78** |
| 64 | 24 / 24 | 3,456 | 4.41 | 5.18 | 4.44 | 3.55 | **2.83** |
| 8 | 8,192 / 8,192 | 131,152 | 10.96 | 11.01 | 10.69 | 12.18 | 11.51 |

The already-owned pbrs route lost all 14 measured cases. The borrowed pbrs route also lost the singleton and the eight 8 KiB pairs. Two long strings per entry reduced the borrowed advantage to a few percent at 512 entries. The 512-short borrowed result is 1.85× Prost on this host. The 2× bindings target remains open. [Every capture, including the length-prefix boundaries](hashmap-stages.csv.gz)

## What happens inside the message

The following phases start with cold generated messages. For 512 short entries, allocating the 49,152-byte vector and converting its strings took 24.82 µs after cloning the table, including freeing short strings and the source table during conversion. Prost adopts the cloned table directly. pbrs adopts the populated typed Vec, paying one additional 56-byte allocation for its nonempty map representation. The generated setter takes ownership of the vector.

| Phase, µs for 512 short entries | pbrs clone then consume | Prost | pbrs borrowed |
| --- | ---: | ---: | ---: |
| Clone input | 23.30 | 23.47 | 0.02¹ |
| Convert to typed entries | 24.82 | 0.02¹ | 19.06 |
| Set field | 0.05 | 0.02 | 0.06 |
| Size cold message | 1.05 | 1.68 | 1.07 |
| Allocate output | 0.06 | 0.77 | 0.65 |
| Write into sized output | 4.56 | 7.92 | 5.54 |
| Drop message | 1.98 | 14.86 | 1.05 |
| Drop output | 1.25 | 1.81 | 1.04 |

¹ This path needs no such operation. The phase still measures the barrier and batch loop. Batching, allocator state and the eight clock windows change absolute times. Compare whole-operation columns across ownership contracts, and use phases to locate work. Summing their timings will give a different number from the public path. Allocator counts and requested bytes do sum exactly.

| 512 entries | pbrs borrowed, calls / bytes | pbrs clone then consume, calls / bytes | Prost borrowed, calls / bytes | pbrs already owned, calls / bytes | Prost already owned, calls / bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| 8 / 8 B | 3 / 60,472 | 1,028 / 118,856 | 1,026 / 69,648 | 3 / 60,472 | 1 / 11,264 |
| 96 / 8 B | 515 / 154,680 | 1,028 / 208,968 | 1,026 / 159,760 | 3 / 105,528 | 1 / 56,320 |
| 96 / 96 B | 1,027 / 249,400 | 1,028 / 299,592 | 1,026 / 250,384 | 3 / 151,096 | 1 / 101,888 |

With a borrowed short source, pbrs requests the typed vector (512 × 96 bytes), the 56-byte map object and one exact output allocation. Borrowed strings through 23 bytes fit inline. Each longer borrowed string adds a buffer because the caller keeps the original. Consuming an owned long String moves its buffer and retains its capacity. These are total requested allocator bytes during the stated window. They exclude any source present before timing, allocator metadata and RSS.

Both codecs walk the map to size a fresh message and calculate the length of each embedded entry again during writing. Both write key and value payloads into the pre-sized output. The writer phases made zero allocator calls, and the pointer to each output Vec stayed stable. Repeated emission from a previously sized message has a different cost because pbrs caches the outer size. This capture uses a fresh message for every operation. [Generated consumers and stage definitions](hashmap-stages.rs)

## Checks and replay

The fixture uses generated `cases.Headers` with `map<string, string> h = 1`, the default HashMap in Prost 0.14.4 and the default pbrs map. Every measured process runs all routes against the same standard HashMap and its copies. Rust can give different maps or processes a different iteration order. Exact byte comparisons apply to the common input's preserved order for unique, nondefault entries. The verifier separately handles empty/default strings and non-ASCII text by decoding with both libraries and checking every key and value. Explicit defaults can have different valid wire representations. Sizes 0, 1, 8, 64 and 512 and string lengths at the inline-storage and varint-prefix boundaries are included. The 8,192-byte strings also cross the outer two-byte length prefix. [Generated fixture hashes and consumer lock](../owned-map-keys-20261207/host.json)

The capture used Linux 6.18.64 x86-64, one shared AMD EPYC 9V74 host, pinned logical CPU 3, Rust 1.100.0, ThinLTO and one codegen unit. The recorded binaries used rustc linked to the cached, locked Cargo dependencies. Timing uses six process-CPU blocks with route order rotated and reversed. A separate counted binary uses the system allocator. Source generation, readback checks and result formatting are outside measurement. Independent-host and broad performance qualification remain open. [Host, binary and source hashes](hashmap-stages-host.json)

Inspect all 14 cases and their allocation counts. Add `--stages` to include all phase rows.

```sh
python3 -B docs/evidence/map-bulk-construction-20261207/hashmap_stages.py
```

To rebuild both generated consumers with the pinned inputs and repeat the capture, supply a new scratch directory and an available Linux CPU. Cargo needs the locked dependencies cached locally. Omit `--measure` to run only the correctness checks, or pass `--prepare-only` to extract the exact sources. Cargo and linker layout can affect the timing. The fresh CSV is written to the scratch directory.

```sh
python3 -B docs/evidence/map-bulk-construction-20261207/replay.py \
  --hashmap-stages --cpu 3 --measure /tmp/pbrs-hashmap-stages
```

A private constructor trial inlined both `LazyStr::from` string conversions, skipped intermediate empty normalization on borrowed strings, and checked emptiness on the original owned String. It regressed the 512-short clone/consume operation from 43.11 to 45.65 µs and borrowed conversion from 19.23 to 20.59 µs in the paired trial. The unchanged executable rerun moved +0.4% and +1.5% in the same cases. Two 96-byte owned strings recovered about 2%, with a 4.4% regression when borrowing the same keys and values. The allocation counts stayed constant. The trial's ELF `.text` was 330,189 bytes against 330,909 at baseline. Supply `--include-trials` with `--hashmap-stages --measure` to repeat the paired constructor experiment with its unchanged-executable control. [Exact private diff](hashmap-constructor.patch.gz) · [Paired trial and unchanged-binary runs](hashmap-constructor-trial.csv.gz)
