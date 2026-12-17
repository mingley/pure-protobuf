# Why the 54-byte stream grows its read buffer twice

**RX-13 · Isolated decoder at [11a7f18](https://github.com/mingley/pure-protobuf/commit/11a7f18f97a633990d406f4cf8ec8de36ba7cad2).**
A full handoff starts the cycle. An incomplete frame later accounts for most
of the requested storage. A change confined to incomplete frames saved
allocations in this replay but needed more input fragments. See the
[live SX comparison](live/README.md) for the p99 cost.

## Where the requests occur

1. At 68 bytes per frame (54 protobuf, 5 gRPC, 9 HTTP/2), frame 1,024
   fills the 69,632-byte buffer. With the frame held, Tokio's next
   `reserve(1)` requests **65,536 bytes**. The pinned bytes crate caps
   its saved original capacity at that power of two.
2. After another 963 frames the new buffer has 52 bytes left.
   On frame 1,988 [read_total](../../../../pbrs-grpc/src/h2_backend/codec/framed_read.rs)
   needs 16 more bytes but requests room for a full 69,632. With the
   preceding frames dropped, the old allocation can grow. Its consumed
   prefix of 65,484 plus 69,632 gives **135,116 bytes**.
3. The new tail fits exactly 1,024 frames again. Releasing each frame
   before the next reserve removed both requests in the probe.

Six such pairs match the [line-info profile](../baseline-54.dhat.gz)
exactly at 12 requests for 1,203,912 bytes. Seven pairs plus one initial
request match the [other profile](../../sx-server/pbrs-54.dhat.gz) at
15 for 1,470,100 bytes. Both peak at 200,652 bytes in two live blocks.
These are aggregate checks. The separate probe identifies each reserve.

## Compare the incomplete reads

The [earlier trial](../README.md) checked each complete frame before
splitting it and lost throughput. The new `spare` trial only runs after
the decoder knows the frame is incomplete. It tries to fit the remaining
bytes and one more for the next read without allocating. On failure it
uses the original reserve. Frame limits and initial capacity stay fixed.

```rust
if !src.try_reclaim(needed.saturating_add(1)) {
    src.reserve(needed.max(target));
}
```

Each cell shows **original → spare** for 30,000 frames of 68 bytes.
A split delivers the first three bytes separately. Held 1 keeps the
current slice through the next reserve. Held 8 keeps a rolling window
of eight frames. The split cases deliberately stress partial reads.

| Split | Held | Buffer bytes requested | Input fragments | Simulated instructions/frame |
| --- | ---: | ---: | ---: | ---: |
| No | 1 | 3,009,780 → 65,536 | 30,015 → 30,030 | 343.38 → 312.18 |
| No | 8 | 2,027,520 → 2,027,520 | 30,015 → 30,015 | 259.71 → 259.73 |
| Yes | 1 | 0 → 0 | 60,000 → 60,000 | 445.04 → 369.12 |
| Yes | 8 | 2,088,890,368 → 2,019,328 | 60,000 → 60,000 | 922.12 → 316.72 |

No increase in buffer requests by byte count appeared in the 42 cases.
In the first row, in-place reclamation moved 1,560 bytes of partial
frames, up from zero. With split reads and one owner it moved 87 bytes,
down from 89,997. At 64 and 128 bytes, whole frames still exhausted
the buffer. A simpler trial reserving just the missing bytes (`need`)
nearly doubled requests by byte count for 65,545-byte frames with
eight held. Trying to reclaim just the missing bytes (`fit`) added
29 requests for split 64-byte frames with one held.

[Raw counts](counts.csv) separate the next reserve, the short-frame
reserve and the handoff. The table sums the first two. The 40-byte
shared-storage bookkeeping at handoff is separate. `moved_B` counts
bytes relocated without an allocator request during incomplete decode.
It excludes copies inside allocations and reallocations. Input fragments
count feeds into this probe. Real socket reads may differ.

[Callgrind instructions](instructions.csv) use a separate binary with
no allocator hooks and include the feed loop, ownership checks and
byte verification. Reallocating can cost more under Valgrind than with
the production allocator. Confirm CPU, retained memory, reads, p99
and rate with [the SX server comparison](../README.md#reproduce)
across plaintext, TLS, single and saturated loads before considering
a change. This experiment does not measure the transport or Tonic.

## Reproduce

From the repository root at the linked revision, keep these evidence
files alongside the source. Use Linux x86-64, Rust 1.100.0, Python
3.12 and Valgrind 3.24.0 with both bytes archives in Cargo's cache.
The [script](replay.py) verifies their lockfile checksums. It extracts
the decoder into scratch space, substitutes a minimal trait and
supplies Tokio's one-byte reserve in the [driver](probe.rs).
It reuses the [allocator counter](../../reflection-person-20261207/parse-cost/alloc_counts.rs)
and [ownership tests](../ownership.rs) and checks the frame limit and
exact allocation boundaries. The instruction counts and allocation
rows repeated exactly here. The workspace lock reproduced the same
allocation rows.

```sh
d=docs/evidence/sx-frame-growth/reserve
tmp=$(mktemp -d)
python3 -B "$d/replay.py" "$tmp/sx" --profile
python3 -B "$d/replay.py" "$tmp/root" --workspace-lock
diff -u "$d/counts.csv" "$tmp/sx/counts.csv"
diff -u "$d/counts.csv" "$tmp/root/counts.csv"
diff -u "$d/instructions.csv" "$tmp/sx/instructions.csv"
```
