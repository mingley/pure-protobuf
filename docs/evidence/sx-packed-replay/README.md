# Replaying cached packed values

**PK-14aa held.** The [two-state cache](direct.patch) removed the earlier
penalty on untouched inputs and unrelated uint64 fields. After a real edit,
reading its short length still cost 12 instructions at 15 bytes and six at
16 bytes. None of these private trials passed every control.

The [baseline](base.jsonl) at [a332b64](https://github.com/mingley/pure-protobuf/tree/a332b64237f135a716f9e9af3102ce1a24ef0b25)
matched all 17 [previous profiles](../sx-packed-cached-write/base.jsonl)
exactly. Each row below is the change in simulated Callgrind instructions
per warmed copy to preallocated output. Each profile recorded 1,024 copies.
All 51 trial profiles inlined the getter.

| Input | [Explicit](explicit.jsonl) | [Direct](direct.jsonl) | [Mixed](mixed.jsonl) |
| --- | ---: | ---: | ---: |
| Untouched slice, 15–17 bytes | +2 | −1 | +6 |
| Untouched shared, 15–17 bytes | +1 | −2 | +4 |
| Edited, 15 bytes | +14 | +12 | +1 |
| Edited, 16 bytes | +9 | +6 | −1 |
| Edited, 17 bytes | +12 | 0 | −1 |
| uint64, 1/6/7/16 elements | +9 | 0 | 0 |
| Empty ZigZag64 | −5 | −5 | −5 |

All patches build on the [private trial](../sx-packed-cached-write/private.patch).
[Explicit](explicit.patch) added a distinct state to forward the original
run. Direct returned heap bytes immediately. Its second state forwarded a
retained run or decoded the final byte of a local array after editing.
[Mixed](mixed.patch) stored an explicit length in that byte. It sent
16-byte payloads to the heap and reintroduced a check on untouched fields.

The [public caller](../sx-packed-cached-write/probe.rs) checked expected
bytes and stable cache addresses. These are release-only experiments.
They omit the private cache getter used by unit tests. The instruction
screen stopped before the 53 operations, eight stages, 23 width controls,
allocation, concurrency, alloc-only or timing qualification. Standard SX
was unchanged. No production change is proposed.

## Replay

Use Linux x86-64, Rust 1.100.0, Valgrind 3.24 and cached dependencies.
From the repository root, check the saved profiles and optionally rebuild
in an empty scratch directory on an available CPU.

```bash
d=docs/evidence/sx-packed-replay
python3 -B "$d/check.py" "$d"
taskset -c 3 bash "$d/replay.sh" "$(mktemp -d)"
```
