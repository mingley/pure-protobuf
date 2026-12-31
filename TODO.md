# Open work

These are the most useful things to improve next. Each one comes from a
measured result. The [gap audit](docs/gap-audit.md) has the full list, with the
finding and the remaining check for each item.

## Priorities

### 1. Change every part of a Google message faster

The best C upb build wins eight of the ten cases that [change all of a message](docs/evidence/kernel-peers-20261231/#what-c-upb-still-wins),
and every scan of a parsed list. It [builds a reply](docs/evidence/kernel-newer-upb-20261231/)
in a third of the time. Setting and writing tagged slots cost the most there.
Edits inside small messages and short repeated byte lists also trail, by less
since the [last round](docs/evidence/kernel-short-20261231/). More special cases will not
close this. Fields at fixed offsets might.

- **Try:** edits, clears and arena fusion.

### 2. Lower the cost of short server streams

With a Tonic client, the server was level with or just behind Tonic on streams of
[two and four replies](docs/evidence/scheduling-20261219/readers/). Start in the
[server's RPC code](pbrs-grpc/src/server/rpc.rs).

- **Measure:** time to the first reply and to completion, with the client fixed.

### 3. Get a valid latency comparison

The [client stream comparison](docs/evidence/slot-order-20261231/) has no run on
a fixed schedule that meets the lag limit, so there is no latency ranking yet.

- **Try:** a common offered rate, with the load generator on a separate core.

### 4. Improve packed fields further

Reads, edits and writes of [packed fields](src/packed.rs) still have slow cases.

- **Measure:** time and retained bytes, on slices and on shared input.

### 5. Parse lists of records with fewer allocations

Lists of records parse at [0.55× C upb with FASTTABLE](docs/evidence/native-nested-20261231/#lists-of-records).
Each record makes seven allocations. An arena was tried and did not pay off.

The [roadmap](docs/ROADMAP.md) covers deployment and release goals.

## Pick a task

List the tasks that are ready, then print one in full:

```sh
python3 scripts/plan-status.py --ready
python3 scripts/plan-status.py --card PK-14
```

1. Check the owner and dependencies in the output.
2. Reproduce the problem on current `main`.
3. Keep the change focused and test the behavior a user can see.
4. Run the [checks for that area](docs/documentation-map.md).

For performance work, record the baseline, source revision, peers, commands and
results. Include what got slower. The
[worker protocol](docs/plan/world-class/README.md#worker-protocol) covers
ownership and review.

New here? Start with the [architecture](docs/architecture.md) and the
[current benchmarks](docs/benchmarks/README.md).
