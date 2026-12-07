# Borrowing resolved fields in Google's generated Rust kernel

The regular and group decoders can borrow immutable field descriptors from the owning MiniTable through scalar, enum and map decoding. Public descriptor and message layouts stay identical. The 40-byte descriptor previously traveled by value through these calls. In the x86-64 optimized build, the original lookup gathered field members onto the stack before calling the field decoder. The candidate passes the existing descriptor pointer. The regular wire loop shrank from 600 to 531 bytes and the per-field decoder from 9,318 to 8,281. [Instruction excerpts](assembly.txt)

Two counterbalanced captures on one AMD EPYC 9V74 host yielded the following paired median ratios. A value above 1 means stock used more process CPU per operation. Each Rust parse creates and drops the message.

| Generated caller | First stock/candidate | Repeat stock/candidate | Candidate wins, both captures |
| --- | ---: | ---: | ---: |
| Six scalar fields, 23 wire bytes | 1.063× | 1.069× | 31/32 |
| Same parse and all six typed getters | 1.057× | 1.044× | 22/24 |
| Field 64 on a 68-field message | 1.133× | 1.090× | 24/24 |
| Same wide message, oneof replacement and repeated value | 1.089× | 1.102× | 24/24 |
| Sparse field 4095 | 1.032× | 1.021× | 20/24 |
| Two packed int64s | 1.005× | 0.992× | 13/24 |
| Nested message | 1.040× | 1.044× | 21/24 |
| One string map entry | 1.023× | 1.016× | 18/24 |
| Empty-wire parse | 0.983× | 0.993× | 10/32 |

In the repeat, the six-field parse took 171.98 ns stock and 161.13 ns candidate. Direct C/upb took 87.01 ns. The six-getter caller took 172.53 ns stock, 162.50 ns candidate and 64.47 ns for generated C++. Each pbrs build made four allocation requests for 310 bytes per six-field parse. C/upb made one for 360 bytes. Allocation meters ran separately at 256 and 512 iterations. Construction controls were mixed, and empty-wire parse favored stock. Results apply to these prewarmed local calls. The 1.5× target against Google remains open.

The regular scalar parse was checked against direct Google C/upb 35.1, and all six getters against generated C++ 35.1. An independent official Rust 4.35.1-release consumer also verified the wide, oneof, sparse, packed, child and map shapes. Both captures recorded zero additional cgroup throttle events. The lifecycle arm order reversed from stock–candidate–candidate–stock to candidate–stock–stock–candidate. The typed and guard loops rotated fixture or implementation order within each block.

## Replay

Verify the archive and recompute all paired ratios from this directory. The CPU columns are stock and candidate median nanoseconds, followed by the median paired ratio, first/second half ratios, wins and range. The Google peer rows use C or C++ as the numerator.

~~~sh
sha256sum -c SHA256SUMS
tar -xzf observations.tar.gz
python3 report.py first second
~~~

For fresh binaries, use two checkouts at `ed631498399144cceff581e0c3112f9faa493771`, with the archived source patch applied to the second. Use Linux with Cargo/Rust 1.100.0, protoc 35.1, the original stage probe directory with its meter and archives, and the C++ peer directory with its shared libraries. The existing replay scripts describe how to prepare both Google peers. Reuse their build outputs across arms. [Lifecycle stage preparation](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/docs/evidence/kernel-upb-lifecycle-20261207/stages/run.sh) · [C++ peer preparation](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/docs/evidence/kernel-upb-lifecycle-20261207/cpp/replay.sh)

~~~sh
gzip -dc candidate.patch.gz | git -C "$CANDIDATE" apply -
python3 build.py --repo "$REPO" --crate "$STOCK" --stage-probe "$STAGES" --cpp-runtime "$CPP" --output "$OUT" --arm stock
python3 build.py --repo "$REPO" --crate "$CANDIDATE" --stage-probe "$STAGES" --cpp-runtime "$CPP" --output "$OUT" --arm candidate
python3 capture.py --bin-dir "$OUT/bin" --cpp-libs "$CPP/gen:$CPP/sysroot/lib" --cpu 2 --output "$OUT/first"
python3 capture.py --repeat --bin-dir "$OUT/bin" --cpp-libs "$CPP/gen:$CPP/sysroot/lib" --cpu 2 --output "$OUT/second"
python3 report.py "$OUT/first" "$OUT/second"
~~~

`builds.json` records tested source, schema, binary sizes/hashes, peers and toolchain. The guard schema comes from the earlier resolved-field experiment. Its new packed, child and map workloads reuse the generated scalar fixture's bindings. Candidate verification also passed 187 crate library tests, 48 kernel integration tests and library Clippy with warnings denied.
