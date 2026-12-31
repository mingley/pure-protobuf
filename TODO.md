# Contributing

Check the [architecture](docs/architecture.md) for entry points and
the [benchmarks](docs/benchmarks/README.md) for measured gaps.

## Current priorities

1. Reduce the cost of storing and copying independent byte strings in the
   [Google kernel](src/runtime/layout.rs). Test edits, clears and arena fusion.
2. Reduce the cost of short [server streams](pbrs-grpc/src/server/rpc.rs).
   Hold the client fixed and compare first reply and completion latency.
3. Recover the 2 to 3% throughput the client gives up at the peer's stream
   limit for [arrival order](docs/evidence/slot-order-20261231/). Compare at a
   common offered rate with dispatch on a separate core.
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
