# Receive credit, stream cancellation and RPC scheduling

December 19, 2026 · AMD EPYC 9V74 · Linux x86-64 · four CPUs of quota, shared host · dev-loop

## Changes in the runtime

| Check | Before | Result |
| --- | --- | --- |
| [Generated extension hosts](../../../src/codegen/rust_out_extensions.rs) | Two copies of a host could both acquire a string policy. A missing host could leave earlier files changed. | [6b0548da](https://github.com/mingley/pure-protobuf/commit/6b0548da014cf55b9618135fced6a9bc47414063) verifies one declaration and initializer in the same file for each host before any rewrites. |
| [Stream retirement](../../../pbrs-grpc/src/h2_backend/proto/streams/retirement_tests.rs) | A driver wake ran under the stream mutex when the last connection handle, closed stream or cancelled stream retired. | [cb9ef76f](https://github.com/mingley/pure-protobuf/commit/cb9ef76f1b30fa8a3d717e7ee691a3bbf5ca8ea0) finishes the transition, then releases the guard before the wake. |
| [Receive credit](../../../pbrs-grpc/src/h2_backend/proto/streams/recv.rs) | Four additional paths woke the connection under the mutex. | [7d65afde](https://github.com/mingley/pure-protobuf/commit/7d65afde2f2a774a9d754d0404891ae4949841eb) finishes both windows and all frame accounting first. |

The [host replay](hosts.py) generates two recursive message trees with
protoc 35.1. One extends the child with bytes and the other with a string
at the same tag. The old helper edited both files on duplicate input and
one file on the missing-host error. The new helper edited zero files for
either error. Both prepared relocated bindings twice with identical output.
A single stale copy with the right symbol remains indistinguishable.
Write failures during the second pass can still leave partial output.

The [five conformance summaries](../../status.md#protobuf-compatibility)
at cb9ef76f use Google's v35.1 runner, two required passes and the
recommended pass. The unregistered binary testee still accepts invalid
UTF-8 in extension 133. Both ways of supplying extension descriptors fix
that case. The three binary-only modes fail qualification on coverage.
The formats adapter and native messages pass all 6,540 cases each time.

```sh
# From a checkout of this revision. Use a new destination for the baseline.
data="$PWD/docs/evidence/scheduling-20261219"
git worktree add --detach ../hosts-before 81f6bf09
(cd ../hosts-before && python3 -B "$data/hosts.py" --baseline)
python3 -B "$data/hosts.py"
for profile in native rust-out-formats rust-out rust-out-registered rust-out-embedded; do
  bash scripts/conformance.sh --testee "$profile" || echo "Failed qualification for $profile"
done
```

## HTTP/2 regression checks

A custom Rust `Wake` tries to acquire both the engine and send-buffer
mutexes without blocking. All three retirement cases failed at
`ac5b73af`. The four receive-credit cases failed against the old logic
in `f971905f`. Each wake now observes both locks available. This covers
connection-driver notification on these paths. Stream-specific waiters
and other frame paths need separate checks.

| Operation | Expected output after the trigger |
| --- | --- |
| Peer already reset the stream | No extra frame |
| Drop the last handle with 32 KiB unread | One `RST_STREAM(CANCEL)` and 32 KiB connection credit |
| Read 32 KiB or manually release it | 32 KiB each for the connection and the stream |
| Discard unread data or grow the connection window | 32 KiB for the connection alone |

The [concurrent reset test](../../../pbrs-grpc/tests/server_stream_reset.rs)
holds a sibling RPC open on a two-slot connection. An independent h2 client
cancels a writer blocked on DATA, resets another waiting for a reply and
lets a third expire. A call above the limit gets `RESOURCE_EXHAUSTED`.
The test checks cancellation origin and count, binary logging, permit return,
slot reuse, the sibling's successful trailers and clean shutdown. It passed
50 separate runs with paused Tokio time.

```sh
cargo test --locked -p pbrs-grpc --lib -- h2_backend::
cargo test --locked -p pbrs-grpc --test server_stream_reset --test resource_bounds \
  --test server_terminal_accounting --test server_deadline --test sv09_streaming \
  --test streaming_final_status --test client_upload_flow -- --test-threads=1
cargo clippy --locked -p pbrs -p pbrs-grpc --all-features --lib --tests -- -D warnings
```
