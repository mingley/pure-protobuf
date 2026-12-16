# Official Google conformance runner with generated Rust bindings

Google’s v35.1 runner drove its unchanged binary-only Rust test program against two runtimes on the same host. One build used the pure-Rust pbrs kernel at `1476e23308825aa2ea6a4298216346358eb88dec`. The other used the official `protobuf = 4.35.1-release` Rust crate and its bundled C/upb. Protoc 35.1 generated identical Rust sources for the request/response protocol, six test message schemas and seven well-known dependencies. Both backends returned the same response variant for every one of the 6,540 named cases in the verbose required run. The repository's native protobuf conformance program has a separate implementation and coverage record. [Official Rust test program](https://github.com/protocolbuffers/protobuf/blob/v35.1/conformance/conformance_rust.rs) · [Native pbrs conformance program](https://github.com/mingley/pure-protobuf/blob/1476e23308825aa2ea6a4298216346358eb88dec/src/bin/conformance.rs)

| v35.1 invocation, maximum Edition 2023 | Successes | Skipped | Expected failures | Unexpected failures | Result for each runtime |
| --- | ---: | ---: | ---: | ---: | --- |
| Required, binary/JSON suite | 2,834 | 2,796 | 0 | 0 | Passed with one recommended warning |
| Required, text-format suite | 0 | 909 | 0 | 0 | All skipped |
| Enforce recommended, binary/JSON suite | 2,834 | 2,796 | 0 | 1 | Failed |
| Enforce recommended, text-format suite | — | — | — | — | Runner stopped after binary/JSON failure |

The required runs exited 0 for both backends. The verbose repeats returned the same totals. Across binary/JSON and text, each produced 2,049 protobuf payloads, 786 parse errors and 3,705 skips. The official Rust test program skips non-protobuf input and non-protobuf output. Recommended enforcement exited 1 for both. No failure lists were supplied. [Per-run totals](suites.csv) · [Named cases and response variants](cases.csv.gz) · [pbrs required](logs/pbrs-required.txt) · [pbrs recommended](logs/pbrs-recommended.txt) · [Google required](logs/google-required.txt) · [Google recommended](logs/google-recommended.txt)

The [December 16 rerun](../kernel-byte-runs/conformance.md) uses
`bash scripts/conformance.sh --testee rust-out` for the current kernel.
It reproduces the same skips and recommended failure.

## The recommended discrepancy

For the `6cccf5a` core archive, the native testee passed all 6,540 cases in
each of two required runs and a recommended run. The same archive under
Google-generated Rust reproduced all 6,540 named outcomes from Google's
Rust/upb testee, including the skips and recommended extension failure.
Eight additional generated copy controls exercised absent children, nested
writes, maps and oneofs. Five of those failed on the earlier kernel.
[Archive, executable hashes and suite counts](candidate-6cccf5a.json) ·
[Copy controls against Google](../kernel-default-view-copy-20261207/README.md)

The earlier `dc94741` core archive reproduced the named official Rust outcomes
with the Google-generated bindings. Its separate native testee passed all
6,540 cases in two required runs and one run enforcing recommendations.
Two new dense/sparse/unknown wire controls agreed across the native
runtime, the pure-Rust Google-compatible kernel and the Google Rust/upb
peer. [Archive, runner and per-suite outcomes](candidate-dc94741.json) ·
[Decoded wire controls](dc94741-wire-controls.json)

The runner expects the Edition 2023 `TestAllTypesEdition2023.extension_string` field 133 to reject invalid UTF-8. The minimum witness is `aa 08 01 ff` (tag 133, length one, byte FF). Both Rust programs accepted the input and serialized the same bytes. Direct C/upb accepted it with a null extension registry and returned `kUpb_DecodeStatus_BadUtf8` with the generated string and bytes extension descriptors registered. A regular string field rejected FF on all four paths. The registered bytes extension, ordinary bytes field, unregistered field 135, valid UTF-8 and empty string behaved as expected. This isolates the consequence of supplying extension metadata. Coverage for generated Rust extension handling remains open. [Eight control inputs](controls.csv) · [Registry probe](extension.c) · [Official conformance case](https://github.com/protocolbuffers/protobuf/blob/v35.1/conformance/binary_json_conformance_suite.cc#L397-L406)

### Why the generated Rust testee misses field 133

Google's public Rust generators at v35.1 and v36.1 return before emitting
extension declarations. The tested v35.1 Rust/upb parser does request the
generated extension registry. Its executable contains zero entries in
`linkme_EXTENSIONS`, so the registry supplies no string type for field 133.
The pbrs Google-compatible backend currently has pointer aliases for extensions.
A full implementation needs generated descriptors, registration for the
containing message and field number, and decoding with that registry. Keep
the registered string, bytes and unregistered controls above in this gate.
[v35.1 generator](https://github.com/protocolbuffers/protobuf/blob/v35.1/src/google/protobuf/compiler/rust/extension.cc#L45-L53) ·
[v36.1 generator](https://github.com/protocolbuffers/protobuf/blob/v36.1/src/google/protobuf/compiler/rust/extension.cc#L45-L53) ·
[Google Rust/upb registry](https://github.com/protocolbuffers/protobuf/blob/v35.1/rust/upb_kernel/extension.rs) ·
[pbrs extension ABI](../../../src/runtime/extension.rs)

For the Google testee whose SHA-256 is recorded in [builds.json](builds.json),
`readelf -SW "$GOOGLE_TESTEE" | grep linkme_EXTENSIONS` shows a zero-byte
section. `nm "$GOOGLE_TESTEE" | grep -E '__(start|stop)_linkme_EXTENSIONS'`
places both bounds at `0xb88d8`.

## Replay

Use a clean pbrs checkout at the commit above, the Google protobuf source checkout at `35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03` (v35.1), the v35.1 `conformance_test_runner`, Rust/Cargo 1.100.0, a C compiler and Python 3.10+. Put `protoc` and `protoc-gen-upb_minitable` from 35.1 on PATH. The Rust test program and generated bindings are compiled unchanged. The public C/upb probe links the same archive as the official Rust crate. The local runner compiled the eight upstream runner sources and seven generated C++ schema sources, linking 35.1 libprotobuf plus Abseil and jsoncpp. The upstream CMake target builds the same runner. [Runner target](https://github.com/protocolbuffers/protobuf/blob/v35.1/cmake/conformance.cmake) · [Tested executable and source hashes](builds.json)

~~~sh
sha256sum -c SHA256SUMS
python3 replay.py --pbrs "$PBRS" --upstream "$GOOGLE_PROTOBUF" \
  --runner "$RUNNER" --work "$FRESH_OUTPUT"
~~~

Each testee runs with `--maximum_edition 2023 --output_dir DIR TESTEE`, again with `--verbose`, and once with `--enforce_recommended`. The replay checks all suite counts, exit codes, warning and failure names, exact case/response-variant pairs and registry controls. It accepts `--binaries PBRS_TESTEE GOOGLE_TESTEE DIRECT_C_PROBE` for replay from prepared binaries.
