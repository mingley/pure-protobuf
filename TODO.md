# Contributing

Check the [architecture](docs/architecture.md) for entry points and
the [benchmarks](docs/benchmarks/README.md) for measured gaps.

## Current priorities

1. Speed up changing [every part of a Google message](docs/evidence/kernel-mixed-20261231/).
   C upb wins six of those ten cases, mostly on small messages. Locks around
   [list slots](src/runtime/slots.rs) and allocating each list cost the most now. Edits inside small messages and repeated byte edits also trail.
   Test edits, clears and arena fusion.
2. Reduce the cost of short [server streams](pbrs-grpc/src/server/rpc.rs).
   Hold the client fixed and compare first reply and completion latency.
3. Repeat the [client stream limit comparison](docs/evidence/slot-order-20261231/)
   at a common offered rate, with dispatch on a separate core. No scheduled
   run has met the lag limit yet.
4. Improve [packed field](src/packed.rs) reads, edits and serialization.
   Measure retained bytes as well as time on both slices and shared input.

The [gap audit](docs/gap-audit.md) lists acceptance checks and compatibility
issues. The [roadmap](docs/ROADMAP.md) describes deployment and release goals.

## Pick a task

```sh
python3 scripts/plan-status.py --ready
python3 scripts/plan-status.py --card PK-14
```

Confirm the owner and dependencies, then reproduce the problem on current
`main`. Keep changes focused and test the public behavior. See the
[worker protocol](docs/plan/world-class/README.md#worker-protocol) and
[checks by area](docs/documentation-map.md). For performance work, record
the baseline, source, peers, commands and results, including regressions.
