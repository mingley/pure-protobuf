# Giving response readers a turn

The [unread burst](../CHECKS.md#two-unread-replies) triggers GOAWAY as
designed. The [reader test](readers.patch) first registers a consumer
on all 256 response bodies. A single duplex write delivers two waves of
73-byte DATA, followed on each stream by a successful trailer. A
current-thread Tokio runtime runs the connection and the consumer.
The connection can read enough frames to trip the limit before the
consumer gets to run.

| Policy | All bodies and trailers read | Unread limit preserved | Read-one limit preserved |
| --- | ---: | ---: | ---: |
| [Unmodified](red.txt) | 0/25 | 25/25 | 25/25 |
| [Wake immediately](wake.txt) | 0/25 | 25/25 | 25/25 |
| [Defer in Tokio](defer.txt) | 25/25 | 25/25 | 25/25 |

[All iterations](results.csv) · [Immediate wake](wake.patch) · [Deferred wake](defer.patch)

The default and experimental drivers use the same fixture at 6beab1e3
with `readers.patch` applied. Both variants stop reading once when charging
another queued small frame on a stream with a reserved event brings
the remaining budget below one quarter. The charge and connection
error rules stay unchanged. Calling `wake_by_ref` immediately still
let the driver run again first. In Tokio 1.53.3,
[`yield_now`](https://docs.rs/tokio/1.53.3/src/tokio/task/yield_now.rs.html)
defers the wake. The working trial polls it once and drops it.
The corrected fixture keeps all body handles alive through the final
PING. An earlier version released them first and saw a normal idle
GOAWAY after validating all 512 messages.

**Both patches are disabled.** The trial depends on how Tokio arranges
a wake when the yield future is dropped after one poll. Task order is
not guaranteed. Test a driver that owns the yield through completion,
including shutdown and cancellation, with separate consumer tasks on
multiple workers. Check fixed-peer CPU, tails and failures with the
benchmark lockfile's Tokio 1.53.1. This fixture cannot establish the
cause of the [36 failures under load](../RESULTS.md#first-rejection).

## Replay

Run in a checkout containing this directory. The first two policies
should fail only the active-reader case with `too_many_data_frames`.
The last should pass all 36 response-reserve tests. Repeat the three
burst cases 24 more times per policy for the table.

```bash
d="$PWD/docs/evidence/scheduling-20261219/admission-queue/indexed/pressure"
out=$(mktemp -d)
git worktree add --detach "$out/test" 6beab1e3
cd "$out/test"
for change in readers wake defer; do
  git apply "$d/$change.patch" || exit 1
  cargo test --locked -p pbrs-grpc --lib -- response_reserve_tests --test-threads=1
  for i in {1..24}; do
    cargo test --locked -p pbrs-grpc --lib -- two_reply_burst --test-threads=1
  done
done
```
