# Checks at a2841fe7

The [response fix](https://github.com/mingley/pure-protobuf/commit/a2841fe7f559081aa1056f7f935ffb218e414952)
passed [3,683 tests](tests.csv) under default features, including 40
hostile-peer and 1,085 serving tests. Three ignored entries ran separately
under the Go retry driver and two resource drivers. Another 136 tests
ran across the 16 integration targets that require extra features.
The all-feature library passed 1,186 tests. [Strict-provenance Miri](miri.txt)
passed 92 admission and retirement tests, including the 15
[registration checks](focus.txt).

The short [HTTP/2 soak](current-h2-soak.json.gz) and
[resource campaign](grpc-resource-campaign.json.gz) ran 60 seconds
each with process limits and debug binaries. Across 135 and 18 drain
samples respectively, active calls, charged bytes and byte tokens
returned to zero. At most one Tokio task remained. Both validators
returned `qualified=false`. The 24-hour run is outstanding.

## Interoperability

[One attempt per case](interop.csv) · [Peer hashes](binaries.sha256) · [Retry results](retry.txt)

| Suite | Passed | Unsupported |
|---|---:|---:|
| Self and grpc-go, plaintext | 46 | 8 |
| Self and grpc-go, TLS | 46 | 8 |
| Native and Tonic in both directions, two codecs | 56 | 16 |
| Local HTTP/2 client cases | 8 | 0 |
| Local HTTP/2 server cases | 2 | 0 |

All unsupported rows are compression cases. Both retry clients made
seven calls in nine attempts, checking ordered replay, pushback,
throttling, recovery and overflow. The fixed Go peer was
[dd51b1c9](https://github.com/grpc/grpc-go/tree/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef)
with Go 1.25.3. The Tonic 0.14.6 peer used the
[existing harness](../scheduling-20261219/tonic-cancel/) built at
a4d00040. Each native endpoint used the new build.

### Original upstream probes

The [original Go runner](upstream/summary.json) at
[d1487957](https://github.com/grpc/grpc/tree/d1487957db6658bc532b72871775148229836627/tools/http2_interop)
still reports **framing 5/6 and TLS 0/3**. The runner also marks a
prebuilt native binary unqualified. Its recorded native SHA-256 matches
the [server](binaries.sha256) used for the other checks.

- The [framing log](upstream/framing-go.log) shows EOF on a frame-size
  limit below the minimum. The pinned [parser](https://github.com/grpc/grpc/blob/d1487957db6658bc532b72871775148229836627/tools/http2_interop/http2interop.go#L51-L80)
  discards GOAWAY frames. The [helper](https://github.com/grpc/grpc/blob/d1487957db6658bc532b72871775148229836627/tools/http2_interop/s6.5.go#L22-L46)
  would also return nil where the test expects an error string.
- The [TLS log](upstream/tls-go.log) shows an ALPN alert outside the
  probe's expected strings. The version test sets a maximum of TLS 1.1
  below the Go client's minimum of TLS 1.2. Go rejects this locally
  before ClientHello. The cipher probe constrains TLS 1.2 suites while
  leaving TLS 1.3 available. Its log omits the negotiated version.

The [independent check](wire.py) uses the same native binary and the
repository's TLS certificates. It [observed](wire.txt) the initial
SETTINGS and `GOAWAY(last=0, PROTOCOL_ERROR)` followed by EOF for
16,383. The 16,384 control received a SETTINGS ACK. Plaintext, TLS 1.2
and TLS 1.3 agreed. Both TLS versions negotiated `h2` and rejected
`h2c` with `no_application_protocol` as specified in
[RFC 7301 section 3.2](https://www.rfc-editor.org/rfc/rfc7301#section-3.2)
and [RFC 9113 section 3.2](https://www.rfc-editor.org/rfc/rfc9113#section-3.2).
These local checks do not qualify the upstream profile.

## Replay

Run in the clean `after` worktree from the [build instructions](README.md#reproduce)
with this report directory in `d` as an absolute path, a fresh
`CARGO_TARGET_DIR` and Go 1.25.3 on PATH. For the failing pre-fix test
use `cargo test --locked -p pbrs-grpc --lib waker_clone` at dca271e6.

```bash
export RUST_TEST_THREADS=1 CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo test --locked -p pbrs-grpc --tests --no-fail-fast -- --test-threads=1
cargo test --locked -p pbrs-grpc --all-features --lib -- --test-threads=1
cargo clippy --locked -p pbrs-grpc --all-features --lib --tests -- -D warnings
MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-strict-provenance" \
  cargo +nightly miri test --locked -p pbrs-grpc --lib -- \
  proto::streams::streams::retirement_tests:: proto::streams::counts::tests::admission_ --test-threads=1
for name in current-h2-soak grpc-resource-campaign; do
  python3 -B "scripts/$name.py" --source "$(git rev-parse HEAD)" --duration 60 \
    --build-profile debug --output "$out/$name"
  python3 -B "scripts/$name.py" --validate "$out/$name/report.json"
done

export MAX_ATTEMPTS=1 GOTOOLCHAIN=go1.25.3
export GRPC_INTEROP_KERNEL_SERVER="$CARGO_TARGET_DIR/debug/pbrs-grpc-interop-server"
export GRPC_INTEROP_KERNEL_CLIENT="$CARGO_TARGET_DIR/debug/pbrs-grpc-interop-client"
export GRPC_HTTP2_CLIENT="$CARGO_TARGET_DIR/debug/pbrs-grpc-http2-client"
export GRPC_INTEROP_TONIC_BIN="$out/tonic/debug/tonic-interop"
export GRPC_INTEROP_GO_CLIENT="$out/go-interop-client" GRPC_INTEROP_GO_SERVER="$out/go-interop-server"
(cd tests/interop/go && go run -mod=readonly ./retry &&
  go build -mod=readonly -o "$GRPC_INTEROP_GO_CLIENT" google.golang.org/grpc/interop/client &&
  go build -mod=readonly -o "$GRPC_INTEROP_GO_SERVER" google.golang.org/grpc/interop/server)
cargo build --locked --manifest-path tests/interop/tonic/Cargo.toml --target-dir "$out/tonic" --bin tonic-interop
export GRPC_INTEROP_SKIP_BUILD=1
bash scripts/grpc-interop.sh
bash scripts/grpc-interop.sh --use-tls
bash scripts/grpc-interop-tonic.sh
bash scripts/grpc-http2-interop.sh --skip-build
bash scripts/grpc-http2-server-interop.sh --skip-build --skip-upstream
python3 -B "$d/wire.py" "$GRPC_INTEROP_KERNEL_SERVER"

mapfile -t extra < <(awk -F, '$1=="complement"{print "--test";print $2}' "$d/tests.csv")
cargo test --locked -p pbrs-grpc --all-features "${extra[@]}" -- --test-threads=1
```

For a fresh upstream run follow the [original probe instructions](../../../tests/interop/README.md).
The recorded run used `python3 -B scripts/grpc-http2-upstream-server-interop.py --skip-rust-build`
with the prebuilt server at `target/debug/pbrs-grpc-interop-server`.
