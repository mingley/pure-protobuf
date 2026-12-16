# CL-09a · Live client upload buffers

**Local dev-loop · December 16, 2026**

At the default queue depth, the generated client requested **1,152 bytes instead of 4,608** for its initial message buffer, saving 3,456 bytes on both upload and bidirectional calls. This measures one allocation per fresh pump. It does not establish throughput, latency, total RPC memory or a Tonic comparison.

| Queue depth | Before | After |
| ---: | ---: | ---: |
| 1 | 4,608 B | 72 B |
| 8 | 4,608 B | 576 B |
| 16 | 4,608 B | 1,152 B |
| 64 or 128 | 4,608 B | 4,608 B |

The [probe](probe.rs) sends 129 numbered requests per call through generated Greeter clients on TCP loopback. It fills the queue before polling each call and leaves a cloned sender open. Every response is checked. Valgrind matches the initial vector address to the allocator request. Each item occupies 72 bytes on this build.

## What happens if a producer refills during the drain?

A separate control starts with a queue-sized vector **on both revisions** and polls a cloned producer as soon as each permit is released. It forces a possible interleaving without estimating how frequently it occurs. Normal Tokio `recv_many` collected 16 messages at the default depth with no growth. With the cooperative budget exhausted, `try_recv` released each permit immediately. The drain still collected 64 messages.

| Initial slots | Normal reallocations | Eager fallback, unguarded | Eager fallback, guarded |
| ---: | ---: | ---: | ---: |
| 1 | 0 | 5 to reach 64 slots | 1 to reach 64 slots |
| 16 | 0 | 2 to reach 64 slots | 1 to reach 64 slots |
| 63 | 0 | 1 to reach 126 slots | 1 to reach 64 slots |
| 64 | 0 | 0 | 0 |

Compared with the previous client's fixed 64 slots, **this fallback can cost one extra reallocation** when a producer refills concurrently. A first overflow can also bring the buffer to 64 slots even when only one extra message arrives. The guard requires a successful receive, initially empty preallocated scratch and a request no larger than one burst. The probe checks existing items, zero initial capacity and larger limits separately.

## Reproduce

Run from this evidence directory in a checkout containing the change. Use Linux with Python 3, Rust, protoc and Valgrind. Each probe instruments only its disposable source archive. Both builds use the same source except for the two client files.

```sh
set -eu
repo=$(git rev-parse --show-toplevel)
probe="$PWD/probe.py"
out=$(mktemp -d)
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1
export CARGO_TARGET_DIR="$out/target"
base=02bdb9dc225729ac5deb47cb9ce645f902c709a7
trial=23b0d9ff6ad74d4a513df589745f4b22d87d39a6
for rev in before after; do
  mkdir "$out/$rev"
  git -C "$repo" archive "$base" Cargo.toml Cargo.lock build.rs README.md src proto vendor pbrs-grpc protobuf-tonic examples |
    tar -xC "$out/$rev"
  if [ "$rev" = after ]; then
    git -C "$repo" archive "$trial" pbrs-grpc/src/client/streaming.rs pbrs-grpc/src/stream.rs |
      tar -xC "$out/$rev"
  fi
  (cd "$out/$rev" && python3 "$probe") > "$out/$rev.json"
done
echo "$out"
```

[Before](before.json) uses `02bdb9d`. [After](after.json) uses that same source with only the CL-09a changes in `client/streaming.rs` and `stream.rs`. Both runs use x86-64 Linux, Rust 1.100.0, Tokio 1.53.3 and Valgrind 3.24.0. Upload and bidi rows record shape, queue depth and requested bytes. Normal and fallback rows record mode, queue depth, initial slots, final slots, messages taken and each reallocation size in bytes.

Related checks from the workspace root use the unmodified test entry points.

```sh
cargo fmt -p pbrs-grpc -- --check
cargo test --locked -p pbrs-grpc --lib --features tower -- client::streaming:: stream::tests:: wire::tests:: server::drain::
cargo test --locked -p pbrs-grpc --test policy_retry --test bidi_completion --test byte_budget_public --test sv09_streaming -- live_upload terminal_bidi public_byte closed_bursts live_producers cancellation_wakes wire_backed
```
