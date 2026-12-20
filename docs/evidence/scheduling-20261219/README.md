# Receive credit, stream cancellation and RPC scheduling

December 19–20, 2026 · AMD EPYC 9V74 · Linux x86-64 · four CPUs of quota, shared host · dev-loop

The [rollover measurements](rollover/) compare read-buffer growth
with the cost of moving incomplete frames. The [scheduled runs](rollover/peer.md)
vary the client and server separately with a fixed Tonic peer.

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

At 94f949e9 the [binding build](../../../tests/rust_out_conformance/build.rs)
collected descriptors during each of the 14 module compilations.
The [replay](extensions/replay.sh) and [comparison](extensions/results.csv)
confirm byte-identical 76,214-byte sets in both modes using static
registration. The stock and embedded modes emitted no sidecar files.

The [five conformance summaries](../../status.md#protobuf-compatibility)
match the first run at cb9ef76f. Both used v35.1, two required passes and the
recommended pass. The unregistered binary testee still accepts invalid
UTF-8 in extension 133. Both ways of supplying extension descriptors fix
that case. The three binary-only modes fail qualification on coverage.
The formats adapter and native messages pass all 6,540 cases each time.

In [the collision tests](../../../src/dynamic.rs), 4c19b012 accepted
two extension bindings for the same host and number, two uses of one
extension name and a collision with an ordinary field. Swapping input
order could replace a verified string with arbitrary bytes. At e72a21e8
both descriptor sets and imported Google descriptors reject these
collisions. Byte-identical repeated imports and the same number on
independent hosts remain valid. This check applies within one pool.
It does not reconcile distinct pools. All 430 focused tests passed.
The [five new runner reports](extensions/conflicts/) match 94f949e9
on counts and individual run outcomes.

At 0d3abf9e both policy paths accepted a verified string at the
exclusive end of its host's range. [898d7c01](https://github.com/mingley/pure-protobuf/commit/898d7c01baaa0c1c7381df221bdf21eb63478fb0)
checks all selected tags against legal field numbers and the host's
half-open ranges. The generator checks every host before writing. With
embedded descriptors a failure at 103 left 101 unregistered on the same
host. The child still rejected invalid UTF-8 on both tags. Manual
registration is unchanged. Consistent but stale descriptors can still
disagree with separately generated code. All 306 library tests and the
embedded policy test passed. All five [official profiles](extensions/ranges/)
matched the previous [collision checks](extensions/conflicts/) in counts
and individual run outcomes. The unregistered failure remains open.

```sh
cargo test --locked -p pbrs --lib --features rust-out-extensions
cargo test --locked --manifest-path tests/rust_out_conformance/Cargo.toml \
  --features embedded-extensions extension_policy_is_scoped
```

[ba8cfc0c](https://github.com/mingley/pure-protobuf/commit/ba8cfc0cc0ddc6c6407f6b33edaee9a77a3ab7eb)
also checks type identity across imports. Previously a duplicate message
could replace the host in the index. Both loaders now reject repeated
type names, including a message and enum sharing one name. Repeated
named imports may differ only in top-level source information.
The [registration check](extensions/registry/) at e4d70c62 also rejects
conflicting UTF-8 policies from separate pools passed to the same builder.
At 88708379 the builder also rejects a declaration that contradicts
a [compiled verification requirement](extensions/compiled/). At 932a4fe7,
both registration methods also preserve [explicitly unchecked declarations](extensions/unchecked/).
Regenerate older bindings to record them. Missing declarations remain undetectable.

The [five v35.1 reports](extensions/imports/) reproduce the previous
counts and outcomes in each pass. Native and formats passed 6,540 each.
Registered and embedded passed 2,835 each, leaving 3,705 unsupported.
Unregistered still misses the recommended UTF-8 check. All 431 focused
tests passed. For an independent check, protoc emitted
`imported_extension.proto` with `--include_imports` both with and without
`--include_source_info` (1,363 and 498 bytes). Both import orders through
both loaders retained source information. Invalid UTF-8 in field 103
failed only on `Host.Child`. Field 104 remained opaque there.

Google's [v35.1 Rust generator](https://github.com/protocolbuffers/protobuf/blob/v35.1/src/google/protobuf/compiler/rust/extension.cc#L49-L54)
omits extension registrations in open-source output. With no declaration,
the same wire tag can describe arbitrary bytes or a verified string.
[The opaque-wire controls](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/kernel-google-conformance-20261207/controls.csv)
compare both interpretations.

```sh
# From a checkout of this revision. Use a new destination for the baseline.
data="$PWD/docs/evidence/scheduling-20261219"
git worktree add --detach ../hosts-before 81f6bf09
(cd ../hosts-before && python3 -B "$data/hosts.py" --baseline)
python3 -B "$data/hosts.py"
cargo test --locked -p pbrs --features rust-out-extensions --lib --test dynamic \
  --test dynamic_required_merge --test json_nested_descriptors --test json_text_ext --test extensions
for profile in native rust-out-formats rust-out rust-out-registered rust-out-embedded; do
  bash scripts/conformance.sh --testee "$profile" || echo "Failed qualification for $profile"
done
```

## Panicking byte owners

The repeated-storage test on 81f6bf09 passed its assertions, then Miri
reported a three-byte leak. The [focused test](../../../src/string.rs)
isolates the same problem with a 37-byte buffer. It retains one successful
copy while converting the last alias. When the external owner panics during
drop, the copy destined for the caller must also be freed.
[0fd7e2d4](https://github.com/mingley/pure-protobuf/commit/0fd7e2d4873445136b2b9098099460fecc9b6f8d)
keeps the copy local until the owner has been dropped. Both tests then
passed with leak checking and strict provenance enabled on Miri
`f80689d74e` (December 18). All 224 no-default-feature unit tests passed.

```sh
# Run the existing arena test at 81f6bf09 and both tests at 0fd7e2d4.
MIRIFLAGS="-Zmiri-strict-provenance" cargo +nightly miri test --locked -p pbrs   --no-default-features --lib -- into_vec_reclaims_the_copy arena_backed_set_preserves_other_slots
cargo test --locked -p pbrs --no-default-features --lib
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

### Returning credit and waking blocked senders

| Witness | Failing revision | Passing revision and observed outcome |
| --- | --- | --- |
| Release two bytes on a ten-byte stream, then pause | aefc746e | 1fd20b47 rechecks the update threshold on DATA and acknowledged window reductions. Three missing updates now reach the wire. Partial reads coalesce, padding counts once and terminal streams need no further credit. |
| Cancel the stream holding the entire send window | ba372c83 | 17c7e461 returns seven reserved bytes to the sibling and emits one CANCEL. The sibling can acquire both locks during notification. |
| Oversized request headers | ba372c83 | 17c7e461 wakes the driver after releasing both locks. The decoder sees HTTP 431 followed by the stream reset. |
| Block new calls at zero concurrency | 4455057f | 1b849a80 takes the current registration once and wakes it after unlocking on SETTINGS, either GOAWAY, EOF and connection failure. Replaced and dropped waiters stay silent. Local GOAWAY leaves the peer limit in force. |

At [46b439dd](https://github.com/mingley/pure-protobuf/commit/46b439dd8e0ed517ad5eff0fcb55bb046371b013)
the library and 12 integration binaries passed 1,245 tests. Two timed
campaigns require separate drivers. The [180 compatibility outcomes](interop.csv)
matched [41c2c2a1](../upload-20261219/interop.csv) case by case, including
34 unsupported combinations. Both clients made seven calls in nine attempts
in the Go retry comparison. This run predates the last row. At 1b849a80
all 1,075 library tests passed, including the five new admission cases.

At 8bddbd92 the same lock probe still failed on five ways of ending
one stream. At e856e09a the stream guard collects pending admission
tasks only when capacity changes with waiters registered. It takes the
registrations before unlocking and calls them afterwards. The driver
coalesces multiple closes in the same critical section. Partial headers
and DATA do not free the slot. A terminal HEADERS or DATA frame, either
reset and dropping the last handle each permit the next request on
stream 3. All 1,080 library tests and strict Clippy passed. This covers
the admission waiters, with other per-stream callbacks still to audit.

The [combined build](https://github.com/mingley/pure-protobuf/commit/d8cc6f77c91c7b6f93bbe11356d5a727e0c28da2)
passed 1,415 tests in 22 binaries and Clippy with all features. The two
ignored campaigns use [separate drivers](#slow-readers). All
[180 interoperability outcomes](integrated-interop.csv) matched the
earlier run case for case. The native, Go and Tonic peers passed 146
cases and reported 34 unsupported. Go and native clients each completed
seven retry calls in nine attempts.

With five more integration binaries, [f48a6104](https://github.com/mingley/pure-protobuf/commit/f48a610468c35c455a6eaf699aec782c2b3a378d)
passed 1,518 tests with the same two campaigns ignored. The [full
interop replay](merged-interop.csv) preserved all 180 outcomes and the
seven calls in nine attempts for each retry client.
At [445189af](https://github.com/mingley/pure-protobuf/commit/445189af47e142f94c22d4ab99df0e0ca28bec60)
the 27 binaries passed 1,524 tests. [Go and Tonic](current-interop.csv)
gave the same outcomes again, including the retry counts. Strict Clippy
reported a test-only warning about a no-op waker. At 56993b3e the test
counts wakes and verifies single delivery. All 1,094 library tests and
strict all-feature Clippy for the library and tests passed.

At [a15805d2](https://github.com/mingley/pure-protobuf/commit/a15805d2709e9b12c51eb2d12f354a8d02e2d813)
the same 27 binaries passed 1,526 tests. The two campaign tests still
require separate drivers. [All 180 results](candidate-interop.csv) and
both retry counts matched. Another 458 tests covered pbrs, repeated
storage and the Google-compatible kernel with `rust-out-extensions`.
Strict Clippy passed for both libraries and all gRPC tests.

After the admission change, [3678399d](admission-queue/README.md#verification-with-the-queue-change)
passed 1,527 tests and nine additional local HTTP/2 and TLS checks.
All 180 peer outcomes matched the preceding run.

[Indexed admission](admission-queue/indexed/) at 9e188dc0 removes the
search for canceled slots on insertion. The [reentrancy checks](admission-queue/indexed/CHECKS.md)
include a waker clone that opens capacity before the poll returns.
A [separate response registration](readers/registration/) still clones
under the stream mutex. Moving that clone outside requires rechecking
for headers and resets before storing a new task.
See [fixed-peer load](admission-queue/indexed/RESULTS.md) for the
distinction between time in registration and RPC latency.

[Repeated fields after edits](../kernel-short-owners/) compare clones
with one, half or all slots changed. [Cornflakes](https://doi.org/10.1145/3600006.3613137)
measures when managing references across NIC transfers costs more than
copying. For in-memory arrays the relevant costs are different. The
experiments count surviving payload bytes, index ranges and replaced
headers, then measure the cost of deciding whether to copy.

The [uint32 trials](packed/starts/) cut full-read time on 256 shuffled
values by about two thirds. [Combining one-byte runs](packed/starts/groups/)
also helped on uniform input. Every version still lost the ascending
int64 control. The [short-read comparison](packed/first/) checks
whether the first allocation and decoder can share one mask.

[Reader scheduling](readers/) at 9561e101 gives ready tasks a chance
to drain small replies as the default framing budget falls. Its
[separate admission trace](readers/overtakes/) follows each waiting
request from the first capacity check to its stream ID and first reply.
The trace code stays out of both the library and the scored binaries.
[Wider wakeups](readers/probes/) limit driver polls before a broadcast.
The [last-slot experiment](readers/challenge/) waits for a competing
request before waking the driver. The same blocked caller can still
be passed on every cycle. A [private submission driver](readers/submission/)
admitted the older request before all 32 followers without requiring
its task to run. No native call uses this experiment.
[Worker counts](readers/workers/) isolate eight uploads against a
Tonic server, including a repeat of the identical client binary.

With the [Tonic cancellation test](tonic-cancel/), both codecs now
exercise a reset after the first streamed response in both directions.
The remaining 16 unsupported cases require compression.

```sh
cargo test --locked -p pbrs-grpc --lib --test pre_shape_reset --test closed_upload_precedence \
  --test regress_metadata --test interop_assertions --test server_stream_reset \
  --test client_upload_flow --test resource_bounds --test server_deadline --test sv09_streaming \
  --test streaming_final_status --test server_terminal_accounting --test resource_qualification \
  --test policy_retry --test retry_deadline_boundary --test closed_upload --test closed_upload_response \
  --test early_upload_response --test prequeued_request_failure --test retry_safety --test pump_panic \
  --test binlog_stream_sender --test binlog --test deadline_admission --test hedge_binlog_order \
  --test framing_overflow --test server_deadline_extended \
  -- --test-threads=1
cargo clippy --locked -p pbrs-grpc --all-features --lib --tests -- -D warnings
bash scripts/grpc-interop.sh
bash scripts/grpc-interop.sh --use-tls
bash scripts/grpc-interop-tonic.sh
(cd tests/interop/go && GOTOOLCHAIN=go1.25.3 go run -mod=readonly ./retry)
```

## Live upload cancellation

The [batch tests](../../../pbrs-grpc/tests/client_upload_flow.rs) advance
paused time inside an encoder. At 0f88fa8c cancellation could yield the
next queued error, and expiry could trigger another byte charge or
another encode in the same poll. At 38546be2 the live and retry pumps
check the same deadline and cancellation signals as closed uploads.

| Event | Before | After |
| --- | --- | --- |
| First payload cancels, sender error queued | INVALID_ARGUMENT | CANCELLED |
| First payload reaches deadline, next charge exceeds budget | RESOURCE_EXHAUSTED | DEADLINE_EXCEEDED |
| First payload reaches deadline | Two encodes | One encode |
| Length callback reaches deadline | Two encodes | Zero encodes |

The 50 combinations cover upload and bidirectional calls with and
without retries. The peer observed a CANCEL reset and no preceding DATA
on 26 open streams. The other 24 cases closed the producer before
dispatch. Byte permits returned to zero. A failed encoder kept its
own error. All 189 tests in nine integration binaries passed.

```sh
cargo test --locked -p pbrs-grpc --no-fail-fast --test client_upload_flow --test closed_upload \
  --test closed_upload_precedence --test closed_upload_response --test early_upload_response \
  --test policy_retry --test prequeued_request_failure --test streaming_final_status \
  --test retry_deadline_boundary -- --test-threads=1
```

## Sizing and application failures

The [upload tests](../../../pbrs-grpc/tests/client_upload_flow.rs) at
b59b2718 exposed five more failures with paused time. Cancelling or
expiring inside `shared_bytes_len` still allowed one payload encode.
An encoder returning UNAVAILABLE or CANCELLED could lose its status to
the timer. An encoder returning DEADLINE_EXCEEDED could report both
attempt and call cancellation to observers.

At [5a7cedff](https://github.com/mingley/pure-protobuf/commit/5a7cedffebdcc6e14e25ece298bbc735e726431c)
the upload checks signals before committing an output buffer. A selected
codec failure retains its origin even when it contains just a code.
Marking a bare application error allocates the boxed status detail.
There are 96 combinations in the batch checks. All 48 live streams reset
with CANCEL before any DATA. In the other 48 the producer closed before
dispatch. All charges and permits returned to zero. The encoder-error
cases cover client streaming, where the call selects the error in the
same poll. A separate bidi writer can still lose the race to the timer.

The same probe failed for a unary call at 80a520a7.
[c0de9bf3](https://github.com/mingley/pure-protobuf/commit/c0de9bf3fe8b7acc3e62fcd1d5aea9693b30a281)
checks cancellation and expiry between callbacks for both unary and
server-streaming requests. The eight cases, including compressed input,
each observed one cancellation, zero payload encodes and no request
headers. The callback already executing must return before the check.
All 75 upload, admission and binary logging tests passed.

## Stream task notifications

At 03127fbf seven [stream tests](../../../pbrs-grpc/src/h2_backend/proto/streams/retirement_tests.rs)
found a lock held during synchronous notification. They cover received
HEADERS and DATA, a reset, opening a stream, sending DATA, either ordering
of stream and connection credit, and EOF with twelve waiting streams.
At [b2751ec2](https://github.com/mingley/pure-protobuf/commit/b2751ec247e90da11f731b5ef52f958325979bc9)
the engine removes registrations during the transition and wakes them
after releasing both locks. A driver and four stream tasks fit inline.
Larger groups use a temporary vector. All 1,088 library tests passed.

`Drop` can also poll the connection when a caller replaces a task.
Five tests at 69f33e52 found the previous owner dropping under lock.
[1491766c](https://github.com/mingley/pure-protobuf/commit/1491766cb54909068447a1b8f025d5d3632b0e8d)
keeps equivalent wakers in place. Replacing a reader, sender, push
waiter, driver or a pair of reset and drain waiters now releases the old
handles after unlocking. Only the current task gets notified. All 264
HTTP/2 tests and 1,094 library tests passed.

At 4792bddf two admission tests still failed when a blocked caller
registered a different task. `AtomicWaker::register` dropped the previous
handle while holding both locks. [f5511a9b](https://github.com/mingley/pure-protobuf/commit/f5511a9bacf7da5746f9bf2c14328363e3fc7e3a)
takes the old handle and defers its release. The capacity check, take and
registration remain under the same lock. Reentry from `Drop` can now open
a slot and wake the new task once. Cancellation leaves no live waiter.
All 266 HTTP/2 tests and 1,096 library tests passed. Repeated polling
on a saturated connection now incurs a clone and drop even for the same
task. Uncontended admission still creates no waiter.

The [queue comparison](admission-queue/) at 86be246f reuses the live
weak slot when replacing a blocked task. At 1,024 waiters a repeated
poll improved 32.3× in a release build and 31.8× with fat LTO. The
one-waiter burst lost about 1%. An insertion still checks the list for
canceled waiters. These isolated costs exclude networking and locking.

```sh
cargo test --locked -p pbrs-grpc --lib --test client_upload_flow --test deadline_admission \
  --test binlog -- --test-threads=1
cargo clippy --locked -p pbrs-grpc --lib --test client_upload_flow --all-features -- -D warnings
```

### Releasing tasks on clean stream retirement

Two [regression tests](../../../pbrs-grpc/src/h2_backend/proto/streams/retirement_tests.rs)
failed at ffc1b77b. The last handle could destroy a reset, drain or push
registration inside the engine. Neither client probe nor the server
probe could acquire both locks. [f26165ce](https://github.com/mingley/pure-protobuf/commit/f26165ce030e018ccff8486d8f7ca944e9caf776)
moves the remaining handles to the release batch before removing the
stream. All three probes observed unlocked state and no stale task woke.

At ba8cfc0c, 1,529 gRPC tests passed in 27 binaries with two ignored
campaigns. [Interop](retirement-interop.csv) matched the previous run
in every case. Go plaintext and TLS each passed 46 with eight unsupported.
Tonic passed 54 with 18 unsupported. Each retry client completed seven
calls in nine attempts.

```sh
cargo test --locked -p pbrs-grpc --lib -- clean_client_retirement clean_server_retirement --test-threads=1
```

See the [27-binary test and peer commands](#returning-credit-and-waking-blocked-senders).

## Slow readers

At [7d65afde](https://github.com/mingley/pure-protobuf/commit/7d65afde2f2a774a9d754d0404891ae4949841eb)
the [same six runs](../../resource-budgets.md#http2-resource-checks) as
[41c2c2a1](../upload-20261219/README.md#bounded-resource-checks) completed
with zero active calls, byte permits and tracked bytes at all 297 drains.
Peaks below cover the bytes charged by each endpoint. They exclude
other process memory. Links lead to the raw compressed JSON reports.

| Workload | Debug cycles | Release cycles | Peak server bytes | Peak client bytes |
| --- | ---: | ---: | ---: | ---: |
| Paused reader, 300 ms, first run | [67](resource/debug-1.json.gz) | [72](resource/release-1.json.gz) | 24,672 | 29 |
| Paused reader, 300 ms, repeat | [68](resource/debug-2.json.gz) | [71](resource/release-2.json.gz) | 30,840 | 29 |
| TLS, gzip and faults, 3 s | [9](resource/debug-mixed.json.gz) | [10](resource/release-mixed.json.gz) | 1,048,585 | 1,048,585 |

All six requested 30 seconds and passed the smoke checks. None qualified
for sustained load. The earlier 300 ms failures remain unexplained.

At [445189af](https://github.com/mingley/pure-protobuf/commit/445189af47e142f94c22d4ab99df0e0ca28bec60)
two longer release runs also passed. All 243 drains reached zero active
calls, tracked bytes and byte permits. The [reader](resource/current-h2-soak.json.gz)
completed 215 cycles in 90.35 s with peaks of 32,896 server bytes and
30 client bytes. The [mixed run](resource/grpc-resource-campaign.json.gz)
completed 28 cycles in 91.35 s with peaks of 1,048,585 bytes at each
endpoint. Both validators returned `qualified: false` for these short runs.

```sh
rev=$(git rev-parse HEAD)
run=$(mktemp -d)
for check in current-h2-soak grpc-resource-campaign; do
  python3 "scripts/$check.py" --source "$rev" --build-profile release \
    --duration 90 --output "$run/$check"
  python3 "scripts/$check.py" --validate "$run/$check/report.json"
done
```

At [3678399d](https://github.com/mingley/pure-protobuf/commit/3678399d7c01c1cdef9c21873b599721f3aeb6de)
four debug runs used the same executable. Every one of 307 drains
returned to zero active calls, tracked bytes and permits. Each mixed
cycle includes a recovery check after a fault.

| Workload | Cycles | Seconds | Peak server bytes | Peak client bytes |
| --- | ---: | ---: | ---: | ---: |
| Paused reader | [134](resource/admission-current-h2-soak.json.gz) | 60.32 | 18,504 | 30 |
| Mixed | [18](resource/admission-grpc-resource-campaign.json.gz) | 63.36 | 1,048,585 | 1,048,585 |
| Paused reader, repeat | [137](resource/admission-current-h2-soak-again.json.gz) | 60.74 | 24,672 | 30 |
| Mixed, repeat | [18](resource/admission-grpc-resource-campaign-again.json.gz) | 62.40 | 1,048,585 | 1,048,585 |

The first combined shell returned status 1 despite two successful
test processes and two valid reports. The cause is unknown. Repeating
each driver, validator and archive comparison with individual exit codes
gave zero at every step. All four retained reports passed independent
validation. To replay, use the loop above twice on a clean 3678399d
checkout with `--build-profile debug --duration 60`, using a fresh
output directory each time. The 24-hour campaign remains open.

## Scheduled load and test coverage

The [CPU placement trial](dispatcher/) checks the first poll and the
matching ready-task workload against the same lag limit. A separate
idle clock loop measures delays without an executor.

The [independent dispatcher](pacing/) accounts for 546,000 scheduled
offers including ready tasks and slow replies. It remains disabled.
The shipping baseline at 7d65afde passed 113 release binary tests, one
fairness test and 102 worker tests. The dispatcher trial ran its 118
release binary tests separately.

```sh
cargo test --release --locked --manifest-path rpc-bench/Cargo.toml \
  --bin rpc-bench --test worker --test fairness -- --test-threads=1
```

## Why vary the connection count?

[R2P2 section 2](https://www.usenix.org/conference/atc19/presentation/kogias-r2p2)
describes the scheduling constraints imposed by multiplexing RPCs on
connections. [Rakaia section 3.3](https://www.usenix.org/conference/osdi26/presentation/yang-rui)
schedules complete requests on local worker queues, including direct handoff
to idle workers. The experiment below asks a narrower question. With two
workers at each endpoint and the same total number of requests outstanding,
what does adding connections change?

The [native picker](../../../pbrs-grpc/src/client/pool.rs) selects a least
loaded slot below its stream limit, rotating ties. The
[Tonic driver](../../../rpc-bench/src/main.rs) uses one connected channel
for one slot and distinct keys with `balance_channel` for four slots.
[Tonic 0.14.6](https://docs.rs/crate/tonic/0.14.6/source/src/transport/channel/service/connection.rs)
reports zero load for a ready connection. Pool selection and its CPU cost
are part of each comparison. Separate [traces](connections.csv) confirm one
or four connect calls and successful accepts for all eight configurations.
They do not measure the distribution of RPCs between sockets.

[Four connections versus one](connections.md) raised the median
rate in 35 of 36 comparisons at 41c2c2a1, including all nine Tonic pairs.
With native endpoints, eight uploads rose to 2.227× and ping-pong to
1.818×. The 128-message pipeline fell to 0.831× and used more CPU at
both ends. Voluntary client switches dropped 84.4% for eight uploads
and just 4.3% for the pipeline. These changes do not establish which
part of the scheduler caused the difference.

[Compared with Tonic at equal counts](pool-peers.md), the native pair
went from 1.310× to 0.771× for 128 replies and from 1.018× to 0.874×
for 128 uploads. Both implementations benefited from more connections.
Tonic benefited more on those two workloads. Six of the 18 fixed-peer
medians fell below parity with four connections. The default stays
unchanged. This study predates the newer transport changes.

[Grouper section 3.3](https://arxiv.org/pdf/2609.14123)
keeps worker identity across a sequential RPC chain and can use that
identity to select a connection pool. To test worker affinity, trace
the worker handling each write alongside the socket counts.
[LibPreemptible Fig. 2](https://arxiv.org/pdf/2308.02896) shows how
the service-time distribution changes the best time quantum. A mixed
unary and long-stream test should report the short calls separately.

## Sharing sender ownership

The [disabled client patch](sender.patch) shares one connection handle
across sender clones. Each clone keeps its own pending request. It costs
an extra allocation per connection and removes the stream mutex from
sender clone and nonfinal drop. The ownership check failed before the
change. The candidate passed 267 focused tests and strict Clippy.

[Sampled CPU stacks](profiles/) put the connection mutex slow path in
48 of 1,014 unary samples before and 35 of 797 with sharing. Eight uploads
went from 32/955 to 42/1,084, and the 128-message pipeline from 2/495 to
2/566. These are small samples of running time. They cannot measure sleep
time or attribute a throughput delta to the lock. Use `python3 locks.py`
in this directory to check the counts.

The profiler runs used gperftools `libprofiler.so` through `LD_PRELOAD`
on the native client alone, `CPUPROFILE_FREQUENCY=500` and
`TCMALLOC_STACKTRACE_METHOD=libgcc`. They used a fixed native server, one
connection and 64 warmups followed by 196,608 unary calls, 131,072 uploads
or 8,192 pipelined calls. The archived stacks come from `pprof --collapsed`.
All timing runs omit the profiler.

Against [fixed servers](connections.md#shared-sender-on-one-connection)
sharing raised the median rate in 13 of 18 workloads. Eight uploads
lost 8.4% against native. Against Tonic, 128 uploads lost 7.1% and
ping-pong lost 5.7%. No gain won more than six of eight blocks.

## Choosing an idle connection

The [picker trial](picker/) visited at most two contiguous ranges,
returning early on an idle connection. At a width of four it was
1.267× faster for a fixed busy pool and 3.415× for an idle one.
All 15,081,164 differential checks agreed. In the [full RPCs](connections.md#first-idle-connection-in-a-pool-of-four)
the median rose in six of nine cases with a native server and three
of nine with Tonic. Long uploads lost 5.2% and 6.8% respectively.
The pipeline with Tonic fell to 0.781×. The shared host and small
isolated cost make attribution uncertain. Both client trials stay disabled.

## Connection study builds

| Frozen build | SHA-256 |
| --- | --- |
| Pool sizes, 41c2c2a1 | `e9dbf0b8b0a3b3ce4be38e41f2a5be04e651236183743402c7c7c2411a30de23` |
| Sender control, 81f6bf09 | `897d9382ff4c935097e1bb4c03d5f8ee3812536c65cf91e98284936a03553cbb` |
| Shared sender, 1251da06 | `a0bff2eceb206bd640db6effd552a7c1647dbecf12e101f08f0a83d3bca106f8` |
| Picker control, 7d65afde | `ed5e7e75ccfd5c8e9b0007b4ac9f4bf97bac7f5a692935ee5b058b8d353ae1d5` |
| Picker trial, c283848f | `154d8a9a091dd5eb4a5be0826c6c9bc37cc6194298a145d92835179ad5d822fd` |

## Replaying the transport comparisons

Run from the checkout containing these drivers. Use Linux, Python 3.11+
and Rust 1.100. See [the build recipe](../../benchmarks/running.md#grpc)
for `build_rpc` and the initial `run` directory. Use a new Cargo target
directory per build. A shared target once reused a sibling worktree's old
library when its source files had earlier timestamps. All endpoint builds
here logged a fresh compile, and the timing scripts used frozen binaries.

```bash
d=docs/evidence/scheduling-20261219
build_rpc 41c2c2a19764dc5e10869b199115161df9f9e970 pool-rpc
build_rpc 81f6bf09dc4cdba57555f91159168395e1c0cc71 stock
build_rpc 7d65afde2f2a774a9d754d0404891ae4949841eb credit
git worktree add --detach "$run/shared-src" 81f6bf09
git -C "$run/shared-src" apply "$PWD/$d/sender.patch"
cargo build --release --locked --manifest-path "$run/shared-src/rpc-bench/Cargo.toml" \
  --target-dir "$run/shared-target"
cp "$run/shared-target/release/rpc-bench" "$run/shared"
git worktree add --detach "$run/picker-src" 7d65afde
git -C "$run/picker-src" apply "$PWD/$d/picker/picker.patch"
cargo build --release --locked --manifest-path "$run/picker-src/rpc-bench/Cargo.toml" \
  --target-dir "$run/picker-target"
cp "$run/picker-target/release/rpc-bench" "$run/picker"
sha256sum "$run"/{stock,credit,pool-rpc,shared,picker}

for codec in prost pbrs; do
  python3 -B bench/rpc.py "$run/credit" "$run/credit-$codec" --before "$run/stock" \
    --native-codec "$codec" --blocks 6 --cpus 1,2 3,4 --warmup-rpcs 8
  python3 -B bench/tables.py rpc "$run/credit-$codec/samples.csv" --blocks 6 --check-runs
  python3 -B "$d/rates.py" "$run/credit-$codec/samples.csv"
done
python3 -B docs/evidence/kernel-rpc-20261219/factorial.py "$run/stock" "$run/credit" "$run/long"
python3 -B docs/evidence/upload-20261219/report.py "$run/long/samples.csv"
python3 -B "$d/pool.py" "$run/pool-rpc" "$run/trace" --strace "$(command -v strace)"
python3 -B "$d/pool.py" "$run/pool-rpc" "$run/pool"
for n in 1 4; do
  cp "$run/pool/$n/samples.csv" "$run/pool-$n.csv"
  python3 -B bench/tables.py rpc "$run/pool/$n/samples.csv" --current-only --check-runs --blocks 8
done
python3 -B "$d/report.py" "$run" --runs "$run/pool"
python3 -B "$d/sender.py" "$run/stock" "$run/shared" "$run/clients"
cp "$run/clients/samples.csv" "$run/sender.csv"
python3 -B "$d/report.py" "$run" --sender --runs "$run/clients"
python3 -B "$d/sender.py" "$run/credit" "$run/picker" "$run/choices" --connections 4
cp "$run/choices/samples.csv" "$run/picker.csv"
python3 -B "$d/report.py" "$run" --sender --connections 4 --runs "$run/choices"
```

The one- and four-connection runs rotate all eight combinations of
client, server and connection count through every position once. Within
each workload every ordered pair of different combinations occurs once
as neighbors. In the sender and picker runs only the client changes.
The four combinations rotate through each position once per CPU
placement. Each server runs the control executable. Separate
processes use disjoint CPU sets 1–2 and 3–4. All runs have two Tokio
workers per endpoint, eight requests in flight, 1 KiB payloads,
plaintext and no compression. These comparisons warm up 64 calls.
The main six-block tables warm up eight. Neither uses profiling,
copy counters or tracing for timing.

All rate ratios and cost changes are medians of within-block comparisons.
Rates are RPC/s. Client CPU in the [pool and sender report](report.py)
uses child user plus system time, including retired threads. Switches count
voluntary client context switches. Server CPU uses process counter deltas
while the client runs and has coarser resolution. Endpoint CPU includes
warmup. Lower CPU, switch and latency deltas are favorable. Call latency
p99 is suppressed below 10,000 completions.

The [TailBench methodology, section IV](https://people.csail.mit.edu/sanchez/papers/2016.tailbench.iiswc.pdf)
separates arrival generation from waiting for responses. Closed-loop
comparisons here do wait for available concurrency. They cannot establish
scheduled latency or overload behavior.

## Native endpoint revisions

Each comparison uses the [same procedure](../../benchmarks/running.md#grpc)
with the two revision variables below. Each comparison covers 486
measurements with Prost and another 486 with generated pbrs on the native
endpoints. The 192 longer measurements switch each native endpoint
independently. The first six blocks and the eight longer ones use
different call counts. Keep them separate.

| Comparison | `stock` | `credit` |
| --- | --- | --- |
| [Admission and upload checks](admission/cases.md) | 7d65afde | d8cc6f77 |
| [Stream notifications](stream-wakes/cases.md) | d8cc6f77 | f48a6104 |
| [Task replacement](endpoints/cases.md) | d8cc6f77 | 445189af |

At d8cc6f77, paired median RPC/s exceeded Tonic on eight of nine
workloads with Prost and all nine with pbrs. With pbrs, ping-pong reached
1.126× for the pair, but only 0.977× for the server with a Tonic client
and 0.924× for the client with a Tonic server. Pipelined pbrs calls lost
24.2% against 7d65afde. Eight uploads with Prost lost all six
blocks (−16.3% median), then gained 9.5% in the longer run with
only five wins in eight blocks. The longer run lost 8.0% on 128 uploads.

At f48a6104, Prost ping-pong trailed Tonic at 0.988×. Generated pbrs
ping-pong reached 1.132× as a pair but trailed with either endpoint fixed
on Tonic (0.981× server, 0.973× client). In the longer runs, the native
Prost pair gained 11.2% on ping-pong. Throughput fell 10.9% on 128 uploads
and client CPU rose 19.1%. The six shorter blocks gained 4.1% on that
same upload shape. These comparisons do not isolate a reliable gain.

At 445189af both pairs led on all nine paired medians. The
[full tables](../../benchmarks/README.md#grpc-with-the-same-codec)
show the six fixed-peer losses and the short and long runs that
disagree. This is the latest complete matrix. Later changes to admission
are outside its scope.

| Input | Frozen release binary SHA-256 |
| --- | --- |
| 7d65afde | `ed5e7e75ccfd5c8e9b0007b4ac9f4bf97bac7f5a692935ee5b058b8d353ae1d5` |
| d8cc6f77 | `ff15c4ad617c2c854dbc5c36b907357c50bdfdc0fe4995f0600ef390eac0a0be` |
| f48a6104 | `6a7896bcbe43e4413a4ff4849cdc765ddd4fdfd785db8ec65645265e14c754cf` |
| 445189af | `c48319e250b8692d4c266ba74507bd681e5948d13cccb530161b4e0320decfbd` |

## Reassembly with a fixed client

The [intact prefix trial](intact/) requests no extra credit. On
d8cc6f77 it reduced median appends to 31.0 MB on zeros and 29.3 MB on
noise. In separate timings, 128 KiB replies gained 10.3% with a fixed
native client and 5.9% with a fixed Tonic client. The trial predates
the stream wakeup changes.

With the [updated patch](intact/repeat/) on 0d0fa722, median appends
fell to 29.36 MB on zeros and 19.92 MB on noise. Both fixed clients lost
throughput on both 128 KiB inputs. Only the native client improved at
16 KiB and 1 KiB. The patch stays disabled.

The [queue probe](rejoin/) measured whether the first part of a split
reply still occupied the tail when the second part arrived. Matching
payloads accounted for 51.86% of copied bytes on zeros and 51.43% on
verified noise by median. Even removing every matching copy would leave
53.35 MB per 302 MB in each workload. The probe leaves DATA unchanged.

These six-block [zero-filled](copy-zero.csv) and [deterministic noise](copy-noise.csv)
replays used one [instrumented client](https://github.com/mingley/pure-protobuf/commit/8b9cd665556cab53712d79c20551779702a84075)
for three servers. Each cell made 36 calls with four in flight and no
warmup. Each call streamed 64 replies with 128 KiB payloads. The
client received 302,008,320 protobuf bytes. The counter sums bytes
appended to the reassembly buffer, including any split gRPC prefixes.
It excludes copies during buffer growth. Direct slices count only
payload. These are copy diagnostics, separate from throughput tests.

| Server | Input | Median bytes appended | Min | Max | Median direct slices |
| --- | --- | ---: | ---: | ---: | ---: |
| 7d65afde | Zeros | 137,830,622.5 | 110,107,200 | 244,727,470 | 1,252.5 |
| 51195f6b | Zeros | 1,704,040 | 1,441,880 | 1,966,200 | 2,291 |
| Tonic | Zeros | 983,100 | 655,400 | 1,704,040 | 2,296.5 |
| 7d65afde | Noise | 93,525,580 | 75,895,325 | 122,297,670 | 1,590.5 |
| 51195f6b | Noise | 1,769,580 | 1,572,960 | 1,835,120 | 2,290.5 |
| Tonic | Noise | 1,638,500 | 1,179,720 | 2,097,280 | 2,291.5 |

The original [whole-write server](https://github.com/mingley/pure-protobuf/commit/51195f6bc9f89a65cef46977403b021110c4ce53)
cut median appended bytes by 98.8% and 98.1%. That server also predates
other changes. The [matched original controls](../recovered-comparison-20261219)
isolate the experiment and show throughput losses in longer runs.
It stays disabled.

Use the build function above and the same credit binary. In these two
files alone, `before` means the whole-write server and `native` means
7d65afde.

```bash
build_rpc 8b9cd665556cab53712d79c20551779702a84075 copy-client --features copy-counts
build_rpc 51195f6bc9f89a65cef46977403b021110c4ce53 whole
for mode in zero noise; do
  opts=()
  if [[ "$mode" == noise ]]; then opts+=(--noise); fi
  python3 -B bench/rpc.py "$run/credit" "$run/copy-$mode" --before "$run/whole" \
    --cpus 1,2 3,4 --blocks 6 --copy-client "$run/copy-client" --first-response \
    --bytes 131072 --replies 64 --in-flight 4 --calls 36 "${opts[@]}"
done
```
