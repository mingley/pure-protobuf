# Storage for a single unknown protobuf field

One unknown varint in a six-field message took five allocations and 342 requested bytes, down from six and 462. A strict parse with all six typed reads and drop ran 1.16–1.17× as fast by process CPU across two ordinary minimal-feature runs and an independent default-feature link. A 68-field oneof control regressed on the ordinary minimal-feature link. This result supports the single-unknown mechanism and leaves a reproducible cost on that link. [Measurements](timings.csv.gz) · [Independent allocation counts](allocations.csv.gz)

The candidate retains the public pointer-sized empty list. Its first record lives in the box, where the old representation had a boxed Vec header plus a separately allocated Vec buffer. On the second record it promotes to a Vec. A retained-out singleton can be refilled. The promoted state costs eight additional requested bytes per populated list on this x86-64 build. The patch includes a layout/retain/order/clone/extend/clear test. Both builds passed it, along with exact-byte forwarding for varint, fixed32, bytes and groups, same-message merge, clone, clear, malformed lengths/groups/varints and missing-required controls. The candidate runtime passed an alloc-only thumbv7em-none-eabi target type-check. [Patch](single-unknown.patch) · [Public generated consumer](probe.rs) · [Direct C/upb oracle](peer.c)

| Strict public call | Paired stock / candidate CPU, minimal first / second | Default-feature control | Requests / requested bytes, stock → candidate |
| --- | ---: | ---: | ---: |
| Six known scalar fields, all getters | 0.994× / 1.001× | 1.005× | 4 / 310 → 4 / 310 |
| Plus one unknown varint | 1.160× / 1.170× | 1.159× | 6 / 462 → 5 / 342 |
| Plus one unknown byte string | 1.144× / 1.146× | — | 7 / 467 → 6 / 347 |
| Plus one unknown fixed32 | 1.167× / 1.177× | — | 6 / 462 → 5 / 342 |
| Plus one unknown group with an unknown varint | 1.277× / 1.286× | 1.267× | 8 / 614 → 6 / 374 |
| One unknown varint, getters and serialize | 1.086× / 1.090× | 1.134× | 9 / 518 → 8 / 398 |
| Two / eight / 32 unknown varints | 1.016× / 1.014×, 1.003× / 0.991×, 0.996× / 0.999× | 1.053× / — / 1.015× | Same counts, 8 additional requested bytes |
| Empty message | 1.023× / 1.026× | 0.969× | 2 / 208 → 2 / 208 |
| Proto2 68-field table, replacing a oneof and reading a repeated scalar | 0.909× / 0.908× | 1.004× | 7 / 1532 → 7 / 1532 |

On the repeat, one unknown varint used 181.86 ns with the candidate and 124.65 ns with Google's direct C/upb 35.1. Both used strict parse and six typed getters. C/upb requested one 360-byte arena block through its allocator. On 32 varints it used 711.82 ns against 669.64 ns for the candidate. The C peer uses the MiniDescriptor from the unmodified Rust bindings, checks reserialized bytes, and rejects the same three malformed unknown inputs. C++ and native production traffic were outside this screen.

## Wide-oneof and empty controls

On the original minimal-feature link, the oneof guard lost 23 of 24 paired blocks. First-run median ratios by stock-first/candidate-first order were 0.919×/0.906×, then 0.907×/0.908× on the repeat. Both orderings show the loss. A separate 12-block capture mixed that frozen pair with two independent LLD text-section shuffles. The same ordinary link returned 0.921×, compared with 1.006× at seed 23 and 0.999× at seed 71. The corresponding one-unknown-varint ratios were 1.166×, 1.164× and 1.165×. This establishes sensitivity to link layout on one host. The specific instruction/cache cause remains unresolved. The default-feature link's empty control lost 11/12 pairs at 42.18 → 43.43 ns, while its wide oneof was 399.03 → 399.19 ns.

Each CPU cell used 12 separately launched process pairs, 1024 warm-up operations and 48,000 measured operations per process in the primary captures or 96,000 in the two follow-ups. Each call went through a black-boxed function pointer, with its input hidden and typed digest checked. Allocator meters used separate binaries at 256 and 512 calls for each primary row and 256 for the default-feature control. The primary captures added zero and two cgroup throttles (48,651 µs in the latter); layout added one (1,248 µs) and defaults added zero. Per-process CPU removes idle waiting but cannot eliminate shared cache or frequency effects. [Exact build identities and cgroup counters](builds.json)

## Replay

Inspect the measurements without a build.

~~~sh
sha256sum -c SHA256SUMS
python3 summary.py
~~~

On Linux with Rust/Cargo 1.100.0, protoc 35.1, GCC 14.2, cached Cargo dependencies and the pinned Google upb archive, the following builds stock and candidate at one source path and runs the generated Rust and direct C checks. The two shuffles require LLD. Use an allowed CPU in place of 2. A second build with `--defaults` and a fresh work directory exercises the ordinary Cargo default feature set. The original independent default-feature control reused a source-identical packaged stock core and directly linked the same driver to each core with rustc at opt-level 3. Both cores had identical dependency crate hashes and enabled features. Build paths and code layout may change timing.

~~~sh
python3 build.py --repo /path/to/pure-protobuf --work /tmp/single-unknown \
  --upb-headers /path/to/protobuf-4.35.1-release/libupb \
  --upb-archive /path/to/liblibupb.a --shuffles
python3 measure.py /tmp/single-unknown --cpu 2 --capture first > first.csv
python3 measure.py /tmp/single-unknown --cpu 2 --capture second > second.csv
python3 measure.py /tmp/single-unknown --cpu 2 --capture layout > layout.csv
/tmp/single-unknown/out/candidate-meter varint 256
~~~
