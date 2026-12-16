# Which protobuf implementation did the runner exercise?

[`6375859`](https://github.com/mingley/pure-protobuf/commit/63758593405e5f7c3b908c608fbffb25bdfc23ed) · [Native summary](conformance.json) · [Google-generated summary](rust-out.json) · [Shared consumer coverage](../../gap-audit.md#local-compatibility-checks-on-december-16)

The official Protobuf v35.1 runner used maximum Edition 2023. The same
Rust kernel source passed the generated getter and wire checks in
[UK-07j](README.md). The two conformance programs have different coverage.

| Test program | Required binary/JSON, each of two runs | Required text | Enforce recommended |
| --- | --- | --- | --- |
| Native pbrs | 5,631 passed | 909 passed | All 6,540 passed |
| Google-generated Rust on pbrs | 2,834 passed, 2,796 skipped, one warning | 909 skipped | One failure, stopped before text |
| Google-generated Rust on C upb | 2,834 passed, 2,796 skipped, one warning | 909 skipped | Same failure, stopped before text |

The two Google-generated programs returned the same **response category**
on [all 6,540 named cases](../kernel-google-conformance-20261207/cases.csv.gz).
This checks whether each response is a protobuf payload, parse error or
skip. It does not compare payload bytes. Google's original Rust program
supports binary input and output. A skip offers no evidence of support.

Both received the warning
`Recommended.Editions.ProtobufInput.RejectInvalidUtf8.String.Extension`.
Enforcing recommendations turned it into a failure. In the
[eight wire controls](../kernel-google-conformance-20261207/controls.csv),
C upb rejected the invalid string when the extension descriptor was
registered. Both Rust programs treated it as unknown data. The same
UTF-8 error in a regular string field was rejected. [Registry details](../kernel-google-conformance-20261207/README.md#why-the-generated-rust-testee-misses-field-133)
explain the remaining gap.

## Run the two checks

From the repository root, use the commands separately. The first builds
the pinned C++ runner and protoc on a cold checkout. Subsequent checks
reuse them. No additional CI job is required.

```sh
bash scripts/conformance.sh
```

The default uses `src/bin/conformance.rs` in release mode and writes
`target/conformance-out/summary.json`. It checks native bindings,
reflection and formats. The following command exits **1** on this
revision because of the skips and the extension failure.

```sh
bash scripts/conformance.sh --testee rust-out
```

[The separate Cargo project](../../../tests/rust_out_conformance/Cargo.toml)
builds Google's original `conformance/conformance_rust.rs` in the dev
profile, with default pbrs features disabled. The pinned compiler
[generates 14 modules](../../../tests/rust_out_conformance/build.rs)
with `--rust_out` and `kernel=upb`. Results go to
`target/conformance-rust-out/summary.json`. Both summaries record the
test program, revision and dirty status. If overriding
`CONFORMANCE_OUTPUT_DIR`, give each command its own directory.

Earlier versions ignored the selector. Both commands ran the native binary.
The [regression tests](../../../tests/interop/test_conformance_summary.py)
exercise both programs, custom Cargo targets, bad selectors and a missing
generated manifest. A failed build cannot reuse a passing report.

[The source check](https://github.com/mingley/pure-protobuf/commit/733dd60c590c3029f447c4f1285a0161d9b464ec)
now verifies the cached Google checkout against `vendor/google/SHA` and
rejects tracked edits. The checkout used for the measurements matched
that pin. Rerunning both commands with the check gave the same counts
and binary hashes.

## Compare to official Rust/C upb

We ran the same pinned runner against both Google programs on one host.
The comparison includes a verbose required run to check response
categories by name. [The recorded peer build](../kernel-google-conformance-20261207/builds.json)
pins the official `protobuf` 4.35.1-release executable, direct C probe
and original Rust source. All three SHA-256 values matched. Our Linux
x86-64 Rust 1.100.0 build used the following binaries.

| File | SHA-256 |
| --- | --- |
| CMake runner | `8a0dc32820b9aa577a2ef0a830fdf0250dd804caf6ed6e0f0180fb1962daec4a` |
| Google-generated Rust on pbrs | `7ae448d56a61d5282fa2f8a07b6baacf77fc5609b45b056fa7c2e82d0fc7afed` |

Use the [peer build procedure](../kernel-google-conformance-20261207/README.md#replay)
to prepare `FRESH_OUTPUT`. Keep its original reference checkout separate
from the candidate. After running the two commands above with default
target directories, compare the results as follows.

```sh
python3 -B docs/evidence/kernel-google-conformance-20261207/replay.py \
  --runner target/conformance-build/conformance_test_runner \
  --work "$(mktemp -d)/compare" \
  --binaries tests/rust_out_conformance/target/debug/conformance-rust-out \
    "$FRESH_OUTPUT/target/debug/google-rust-upb-35" "$FRESH_OUTPUT/direct-upb"
```

A successful replay means both programs reproduced the recorded behavior,
including the known failure. The strict qualification remains open.
