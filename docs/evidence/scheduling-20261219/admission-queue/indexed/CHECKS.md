# Admission correctness and resource checks

## Waker callbacks

On 48abf11b with the [regression test](https://github.com/mingley/pure-protobuf/commit/08fa83cb46bb163925e72a5a3bb6c065af902b46),
the [clone probe](../../../../../pbrs-grpc/src/h2_backend/proto/streams/retirement_tests.rs)
found an engine lock held. A clone can reenter the connection or cancel a
sibling. In the early indexed prototypes it could deadlock on the new
registry lock. Initial registration and
replacement both clone outside the locks. When the clone applies SETTINGS
to open capacity, the same poll admits stream 1. Task replacement installs
the new registration before releasing the old handle.

The test-only [vtable](../../../../unsafe-invariants.md#stream-storage-and-retirement)
does not own data through its pointer. The probe tries both locks and
keeps the test peer alive if either is busy. It can report a regression
without blocking on peer destruction. No new unsafe code runs in production.

[9e188dc0](https://github.com/mingley/pure-protobuf/commit/9e188dc06ea1bbdaa3424bae50689e689ef2d550)
passed [85 strict-provenance checks](miri.txt), including stale
registrations after slot reuse and round rollover, cancellation racing
with drain, task destruction after unlocking, and stream retirement.
[The HTTP/2 peer test](../../../../../pbrs-grpc/src/h2_backend/admission_tests.rs)
also cancels three of six callers while capacity is one. It fills the
holes, checks for no premature request, then admits one caller per peer
reset with consecutive odd stream IDs.

```sh
cargo test --locked -p pbrs-grpc --lib -- admission --test-threads=1
MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-strict-provenance" \
  cargo +nightly miri test --locked -p pbrs-grpc --lib -- \
  'proto::streams::streams::retirement_tests::' 'proto::streams::counts::tests::admission_' --test-threads=1
```

## Terminal stream IDs

A separate test at 8edc5cc7 mixed the private immediate and waiting
interfaces. At zero peer capacity, consuming the penultimate ID left
the waiter pending as expected. Consuming the final ID also left it
asleep even though another poll would now return `OverflowedStreamId`.
Both valid HEADERS and a request rejected during URI conversion
reproduced this failure.

[fe28c3d0](https://github.com/mingley/pure-protobuf/commit/fe28c3d006dbf3db40c74a74301c12a0d7c30bea)
notifies blocked callers as soon as the final client ID is consumed.
The existing guard delivers one wake after unlocking on both paths.
The failed poll leaves the pending request intact. The normal gRPC
client uses waiting admission. We did not find a public caller mixing
the two interfaces. The [client measurements](RESULTS.md) predate
this private-interface fix.

```sh
cargo test --locked -p pbrs-grpc --lib -- last_legacy_id --test-threads=1
cargo test --locked -p pbrs-grpc --all-features --lib -- --test-threads=1
MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-strict-provenance" \
  cargo +nightly miri test --locked -p pbrs-grpc --lib -- \
  'proto::streams::streams::retirement_tests::admission_' --test-threads=1
```

All 1,106 library tests passed with default features and 1,172 with all
features at fe28c3d0. Both new tests also passed among 12 focused
admission checks under strict-provenance Miri. Strict all-feature
Clippy passed for the library and tests.

## Two unread replies

[6beab1e3](https://github.com/mingley/pure-protobuf/commit/6beab1e3a261a7968a0a18f9f8b938c5e608e14c)
reproduces the [overload error](RESULTS.md#first-rejection) with a
[controlled peer](../../../../../pbrs-grpc/src/h2_backend/response_reserve_tests.rs).
One uncompressed protobuf reply containing a 64-byte body occupies 73
bytes with the nested message and gRPC header. The peer sends each reply
in one non-final DATA frame. It keeps the first response unread on 256
streams. Each first frame uses one reserved slot. A second frame costs
183 of the 25,600 shared units. After 139 second frames and trailers the
peer still gets a PING acknowledgment. Frame 140 triggers GOAWAY with
`ENHANCE_YOUR_CALM` and `too_many_data_frames`. Consuming both replies
on one stream before that frame moves the limit to 141. Neither the
[default budget](../../../../resource-budgets.md#5-http2-flow-control-and-framing)
nor the per-stream reserve changed. The 35 response-reserve tests,
the two new cases with all features and strict Clippy passed.
The [active-reader experiment](pressure/) tests whether readers run
soon enough to avoid this error.

```sh
cargo test --locked -p pbrs-grpc --lib -- response_reserve_tests --test-threads=1
cargo test --locked -p pbrs-grpc --all-features --lib -- two_reply_burst --test-threads=1
```

## Interoperability

Both [9e188dc0](tests.csv) and [54f2b2fa](batch/tests.csv) passed 1,534
tests across 27 binaries, with two campaigns run separately. Both passed
strict Clippy and 85 focused Miri checks ([final](miri.txt),
[intermediate](batch/miri.txt)). The [final](interop.csv) and
[intermediate](batch/interop.csv) results matched every earlier case.
Go plaintext and TLS each passed 46 with eight unsupported. Tonic
passed 54 with 18 unsupported. Both retry clients completed seven
calls in nine attempts. Nine more local HTTP/2 and TLS checks passed.
The 34 unsupported cases cover per-message compression and two
explicit cancellations after the first reply.

[Suite, mixed peers and retries](../../README.md#returning-credit-and-waking-blocked-senders) · [Local peers](../README.md#verification-with-the-queue-change)

## Resource runs

The [HTTP/2 smoke test](current-h2-soak.json.gz) recorded 136 drains
and 544 completed streaming calls. The [mixed fault campaign](grpc-resource-campaign.json.gz)
recorded 18 drains and 72 completed streaming calls. Every drain reported
zero charged bytes, byte tokens and active calls, with one live
Tokio task at most. These counters cover the tracked buffers. They
exclude retained slab capacity and allocator high-water memory. Both
debug campaigns ran for at least 60 seconds. The 24-hour qualification
remains open. The [intermediate smoke](batch/current-h2-soak.json.gz)
and [mixed campaign](batch/grpc-resource-campaign.json.gz) also passed.

Run the following in a clean checkout of 9e188dc0. Use 54f2b2fa to
replay the intermediate build.

```bash
out=$(mktemp -d)
for study in current-h2-soak grpc-resource-campaign; do
  python3 -B "scripts/$study.py" --source "$(git rev-parse HEAD)" --duration 60 \
    --build-profile debug --output "$out/$study"
  python3 -B "scripts/$study.py" --validate "$out/$study/report.json"
done
```
