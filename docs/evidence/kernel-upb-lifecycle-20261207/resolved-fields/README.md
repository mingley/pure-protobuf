# Resolved field writes in the generated Rust kernel

The decoder already has a field descriptor and slot index after wire lookup. The candidate uses them to write the value and presence flag for ordinary fields. Oneofs and irregular slot layouts retain the general setter. The public `MsgData.has: Vec<bool>` representation and allocator requests stay unchanged.

On this AMD EPYC 9V74 host, six scalar getters after parsing a 23-byte message used less CPU in 15 of 16 paired blocks. The paired baseline/candidate median was 1.032× on the first capture and 1.026× on the second. Google C++ used 0.365× and 0.380× the candidate CPU on the same typed digest. The lifecycle benchmark times parse and drop, with all six getters and reserialization checked outside the timed loop. Its first capture gave 1.019× and 1.039× in opposite-order halves. The quiet repeat gave 1.027× and 1.204× with substantial baseline drift. C/upb used 0.532× the candidate CPU on this repeat. These are single-host process CPU measurements from generated protobuf consumers. The 1.5× kernel goal against Google remains open.

| Generated schema and wire | Baseline → candidate CPU ns/parse | Paired baseline/candidate | Candidate wins |
| --- | ---: | ---: | ---: |
| 68-field table, ID and field 64 | 197.45 → 190.29 | 1.037× | 12/16 |
| Same table, oneof replacement and repeated field | 486.28 → 479.46 | 1.015× | 12/16 |
| Three-field sparse table, ID and field 4095 | 92.63 → 89.93 | 1.035× | 12/16 |

Each wide/sparse row uses both arms built with the same MiniDescriptor skip correction. The earlier guard stopped when the stock field 4095 getter returned the wrong value. Its two partial cells for other shapes are excluded. Each corrected cell checks the typed digest, warms for 10,000 parses and measures 80,000 using process CPU time. Sixteen blocks alternate binary order and rotate shape order. Both eight-block halves favored the candidate on all three fixtures. Capture one recorded 25 additional cgroup throttles. The second lifecycle capture and corrected wide capture each recorded zero.

Allocation probes ran separately at 256 and 512 iterations. Both Rust builds made four allocations totaling 310 requested bytes per six-field parse, versus one allocation of 360 bytes for C/upb. New, parse-empty and five clone controls show mixed CPU effects. Across the two captures, each clone fixture had a median between 0.991× and 1.019×. All Rust clone allocation counts and byte totals matched across builds. The narrow Rust executables grew by 616–648 bytes, depending on the consumer. The typed getter results, allocation counts and large/sparse guards support the field-write change on these fixtures. Cross-architecture and production traffic measurements remain open.

## Replay

Run the following from this directory to verify the shipped data and print each fixture's paired result.

~~~sh
sha256sum -c SHA256SUMS
python3 compare.py
~~~

To rebuild the large/sparse guard, put two source trees on the same revision with the field-number correction. Apply the archived patch to the second with `gzip -dc candidate.patch.gz | git -C /path/to/candidate apply -`. The shipping change is commit `6993b0cb9588ccbfe10f2a8dc31516d4efa12eb2`. Supply protoc 35.1, Linux, Rust/Cargo 1.100.0 and a CPU from the local affinity mask. The driver uses Cargo release builds, the included dependency lock and fresh output. `CARGO_TARGET_DIR` can point to an existing build cache. The recorded builds used source `6efb67c67a7bc32fb32e82a23a32b729a49d8b8f` plus the skip-digit fix from `35cb2e07b7d383245fff8323ff27c412cca178f0` in both arms.

~~~sh
python3 replay_guard.py --baseline /path/to/fixed-pbrs \
  --candidate /path/to/fixed-pbrs-with-candidate --cpu 2 --output /tmp/slot-guard
~~~

`builds.json` records the original paths, binary and peer hashes, compiler, cgroup and machine. `all-samples.csv.gz`, `fixed-wide.csv` and `allocations.csv` retain the measurements. The lifecycle A/B orders were baseline–candidate–candidate–baseline, then the reverse. The six-getter and clone experiments rotated arms within each block. The scripts and fixture sources for the narrow lifecycle, C++, and clone consumers are in the original evidence packets. [Lifecycle stages](https://github.com/mingley/pure-protobuf/tree/6efb67c67a7bc32fb32e82a23a32b729a49d8b8f/docs/evidence/kernel-upb-lifecycle-20261207/stages) · [C++ typed consumer](https://github.com/mingley/pure-protobuf/tree/6efb67c67a7bc32fb32e82a23a32b729a49d8b8f/docs/evidence/kernel-upb-lifecycle-20261207/cpp) · [Clone and allocation consumers](https://github.com/mingley/pure-protobuf/tree/6efb67c67a7bc32fb32e82a23a32b729a49d8b8f/docs/evidence/kernel-clone-20261207)
