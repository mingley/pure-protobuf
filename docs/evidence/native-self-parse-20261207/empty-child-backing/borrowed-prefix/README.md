# Leading empty metadata in the borrowed slice parser

A private generated `Envelope::merge_bytes` prototype consumed a leading canonical empty metadata field before entering the existing parser at offset two on the original slice. It applied when the field was absent and depth allowed the child. It validated the empty child before installing it. The public low-level merge and the shared-input entry point kept their shipping code. This reduced CPU and allocator requests for a large leading empty field. Four paired captures also found more CPU on a common 8-byte body with no metadata. The prototype was held. [Earlier copy investigation and the shipping boxed selector](../README.md)

Median process CPU is in ns per complete parse, metadata presence and ID read, body length read and drop. The two percentage columns give the paired median changes of two six-block captures each. Swapping the generated modules exchanges type placements in the same executable. The last column uses the original generated source for both types.

| Borrowed Envelope | Shipping / trial / Prost, ns | Original placement | Swapped placement | Unchanged control |
| --- | ---: | ---: | ---: | ---: |
| 8-byte body, metadata absent | 42.5 / 43.9 / 31.1 | +3.8%, +3.2% | +6.3%, +1.8% | −0.1%, +1.6% |
| 8-byte body, empty metadata first | 126.8 / 120.5 / 33.2 | −5.1%, −5.6% | −6.0%, −5.1% | 0.0%, +0.6% |
| 8-byte body, nonempty metadata first | 139.6 / 141.2 / 36.9 | +0.8%, +1.4% | +2.9%, +1.2% | +0.6%, −0.1% |
| 4 KiB body, empty metadata first | 296 / 216 / 165 | −27.3%, −28.5% | −24.6%, −29.8% | +0.4%, −0.3% |
| 64 KiB body, empty metadata first | 3,043 / 1,936 / 2,510 | −36.2%, −36.7% | −37.2%, −37.0% | +1.9%, −0.2% |
| 64 KiB body, empty metadata last | 3,082 / 3,094 / 2,647 | +0.1%, +0.2% | +0.2%, 0.0% | −0.8%, −1.3% |

The 64 KiB leading-empty case went from 3 allocator requests / 131,248 B to 2 / 65,688 B. Prost requested 1 / 65,536 B. Empty-last kept all three shipping requests. The short absent-metadata case made zero pbrs requests and one 8-byte Prost request. Merging an empty first occurrence followed by a scalar went from 118.1 to 105.4 ns, against 15.4 ns in Prost. Normal nonempty duplicates and nonminimal zero length encodings use the regular parser. [All 48 slice/shared rows and both placement controls](observations.tar.gz)

Each measured binary checked 24 messages with borrowed slices and shared Bytes. Checks covered exact cross-encoded bytes, metadata presence, an already-mutated child, malformed partial state, unknown fields and depths 99, 100 and 101. A direct call to `merge_inner` kept the original input in the caller's backing slot after an empty field and after a malformed duplicate. The trial's generated change was limited to one borrowed parser wrapper. This capture verified shared-input wire output; the separate segmented pointer-forwarding benchmark remains in the earlier evidence. [Exact changes to the caller and the generated wrapper](inputs.patch.gz)

The capture linked the pbrs runtime compiled from `73738704d093cc9b01f2a3f277b5131d73bfeeab` with the locked Prost 0.14.4 peer and the previously frozen default bindings. It used Rust 1.100.0, ThinLTO, one codegen unit and CPU 3 of a shared Linux AMD EPYC 9V74. Allocation counters ran in separate optimized binaries. Independent-host qualification remains open. [Build and observation hashes](environment.json)

```sh
proof=docs/evidence/native-self-parse-20261207/empty-child-backing/borrowed-prefix
python3 -B "$proof/run.py"
python3 -B "$proof/run.py" --prepare /tmp/pbrs-private-prefix --cpu 3 --measure
```

Omit `--measure` to verify only the source extraction, exact experiment and consumer hashes. A measured rebuild uses a Cargo target with the locked dependencies available offline.
