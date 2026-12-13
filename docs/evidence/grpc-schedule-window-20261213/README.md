# Did both gRPC clients offer every scheduled call?

**SB-27g · December 13, 2026 · Local correctness check.** For a quick check
on your machine, see [Check that both clients had the same work](../../../rpc-bench/README.md#check-that-both-clients-had-the-same-work).

The original `rpc-bench load` could report success after a late wake
dropped the last part of the schedule. In one run the native client offered
24 of 32 calls. A Tonic run offered 9 of 11. Every recorded unary call
succeeded. Comparing those totals as if both clients had received all the
same scheduled work would reward an incomplete run.

## How the counts changed

The [probe](probe.py) ran both clients against one separate Tonic 0.14.6
server per invocation, on plaintext loopback with Prost 0.14.4 on both
sides. Two warmup calls precede each cell. All rows below are **offered
calls**, including immediate rejections. The first two columns of results
use `20a8d143fbc1d585418f1973e6b2dc06ca81011e`.
The last two use `3105cc6c08ca55860511793ad5b69af23c29b724`.

| Case | Due | Native before | Tonic before | Native after | Tonic after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Constant unary | 32 | 24 | 32 | 32 | 32 |
| Constant unary with full offer trace | 32 | 29 | 31 | 32 | 32 |
| Seeded Poisson unary | 11 | 11 | 9 | 11 | 11 |
| Fixed count unary | 4 | 4 | 4 | 4 | 4 |
| Slow server stream, one permit | 32 | 31 | 29 | 32 | 32 |

- Constant load uses 8,000/s for 4 ms. The first offset is 0 and the last
  is 3,875,000 ns. The call due exactly at 4 ms is outside the window.
- At 5,000/s with seed `0x5eed20260918`, the 11th and 12th Poisson arrivals
  fall at 2,316,648 and 2,529,998 ns. The window ends at 2,500,000 ns.
- The fixed count stops after four offers at 1,000/s within a one-second
  window. All unary cases exited successfully.
- The slow case uses the same 32-slot schedule and a 50 ms gap between
  two replies. On each client one call completed. Before the change 30
  native and 28 Tonic calls were rejected. Afterward both rejected 31.
  Every slow case returned exit code 1 and saved its counts.
  The trace records eight decisions. Its `omitted` count covers decisions
  included in the aggregate totals.

## How to read a late run

Constant and Poisson loads now share one admission loop. The scheduled
offset decides whether a call belongs in the window. Every late attempt
uses the original due time and the same nonblocking permit check.
A late run can therefore show higher lag, more rejections or a longer
elapsed time. Throughput includes catch-up and drain.

A generator that falls far behind must eventually stop. It attempts at
most 4,096 late offers after the end of the window. At 32,000/s this
allows up to 128 ms of overdue constant arrivals. The count bounds extra
work, regardless of the configured rate or trace length. If another
arrival was due, `first_unoffered_ns` identifies the first missing offset.
That report contains **only the observed prefix**. The CLI saves it and
exits with failure. Rust report validation, the fairness check and the
Python smoke validator also reject it. No synthetic queue rejection or
transport failure is added.

Older reports without the marker can still be incomplete. Reconcile
duration-limited runs against the intended schedule. Check the count cap,
rounded period or seeded gaps and any explicit early stop. Rebuild both
sides when the expected count is unknown.

## Reproduce

Run from the repository root with Rust 1.100.0, `protoc` 35.1, Python
3.12 and a populated Cargo cache. The probe uses a debug build and
temporary local reports. Use the probe from this checkout with either
binary. Pass `--baseline` only for the older binary. Exact old counts
depend on timer scheduling.

```sh
export CARGO_NET_OFFLINE=true
manifest=rpc-bench/Cargo.toml
study=docs/evidence/grpc-schedule-window-20261213
export CARGO_TARGET_DIR="$(mktemp -d)"
cargo build --locked --manifest-path "$manifest" --bin rpc-bench
python3 -B "$study/probe.py" "$CARGO_TARGET_DIR/debug/rpc-bench"
cargo test --locked --manifest-path "$manifest" --bin rpc-bench \
  --test worker --test fairness --test tonic_fairness --test load_shapes
cargo clippy --locked --manifest-path "$manifest" --bin rpc-bench --tests -- -D warnings
cargo fmt --manifest-path "$manifest" -- --check
python3 -B -m unittest tests.test_grpc_load_smoke tests.test_counter_campaign -q
```

The [unit test](../../../rpc-bench/src/load.rs)
`delayed_open_loops_keep_the_last_scheduled_arrivals` forces a stall
through the end. It saw one callback instead of four on the baseline.
It checks exact spacing, exclusive end, rejection callbacks and the
aggregate-only worker path. The [CLI test](../../../rpc-bench/tests/load_shapes.rs)
checks both clients with both distributions.

The final probe returned identical counts on three runs. The overload
case schedules 10,000 arrivals one nanosecond apart. All three runs
reported the first missing offset as 4,097 ns and returned exit code 1.
The number offered before the window closes depends on the machine.

The 106 benchmark binary tests, 97 worker tests, 14 load shape tests
and both fairness suites passed. The Python smoke and counter campaign
suites passed 41 tests. Strict benchmark Clippy and formatting passed.

## What remains open

These short runs check accounting. They establish no throughput, CPU,
allocation or latency advantage. RX-10 still needs [generator headroom](../grpc-constant-pacing-20261211/README.md)
on isolated cores, matched admission, per-side CPU and allocation windows,
and first-send to first-drain timing with the same producer and queue depth.
