# Large messages in bulk

On loopback, a stream of 64 KiB messages is limited by the sender's `writev`.
A receiver that keeps up sleeps between messages, and the sender pays 8 to
10 µs to wake it each time. Four changes cut that cost and the copies around it.

- After 32 fast reads of 64 KiB, a plaintext socket asks Linux to wake it only
  once 128 KiB are waiting (`SO_RCVLOWAT`). A timer lowers the mark when input
  stops.
- With DATA frames of 16 to 256 KiB, a read ends at a frame boundary and goes
  into a released buffer.
- The connection gives readers a turn after each 256 KiB.
- When the send queue is full, a sender waits until a whole message fits.
  It used to top the queue up with a piece, which split every later message.

Payloads use Prost over plaintext on one connection, with two CPUs per
endpoint on a shared four-CPU Linux host. Before is f34f94c. Each cell is the
median ratio to a Tonic client and server over eight paired blocks.

| Workload | Client, before → now | Server, before → now | Both ends, before → now |
| --- | ---: | ---: | ---: |
| 64 replies of 64 KiB, 4 calls | 0.81 → 1.13 | 1.01 → 1.00 | 0.95 → 1.19 |
| 64 uploads of 64 KiB, 4 calls | 1.09 → 1.02 | 0.81 → 1.14 | 0.93 → 1.22 |
| 16 replies of 64 KiB, 1 call | 1.15 → 1.11 | 1.10 → 1.06 | 1.23 → 1.24 |
| 16 uploads of 64 KiB, 1 call | 1.04 → 1.09 | 1.09 → 1.05 | 1.03 → 1.11 |
| 16 replies of 64 KiB, 32 calls | 0.92 → 0.88 | 0.99 → 0.99 | 1.00 → 1.11 |
| 16 uploads of 64 KiB, 32 calls | 1.16 → 1.17 | 0.84 → 1.12 | 1.00 → 1.22 |
| 256 replies of 16 KiB, 4 calls | 1.03 → 1.11 | 0.91 → 1.16 | 1.00 → 1.36 |
| 256 uploads of 16 KiB, 4 calls | 1.03 → 1.06 | 0.89 → 1.10 | 0.92 → 1.22 |
| 8 replies of 1 MiB, 4 calls | 1.00 → 1.01 | 0.93 → 0.97 | 0.94 → 0.88 |
| 8 uploads of 1 MiB, 4 calls | 0.90 → 0.91 | 0.95 → 0.93 | 0.86 → 0.89 |
| 1,000 uploads of 1 KiB, 4 calls | 1.05 → 1.09 | 1.02 → 1.25 | 1.06 → 1.24 |
| Unary 64 KiB, 1 call | 1.56 → 1.70 | 1.07 → 1.07 | 1.88 → 1.78 |
| Unary 64 KiB, 16 calls | 1.20 → 1.28 | 1.02 → 1.21 | 1.16 → 1.46 |
| Unary 1 KiB, 1 call | 1.64 → 1.66 | 1.07 → 1.06 | 1.97 → 2.00 |
| Unary 1 KiB, 64 calls | 1.42 → 1.38 | 1.17 → 1.16 | 1.75 → 1.76 |
| 8 ping-pongs of 1 KiB, 8 calls | 1.03 → 1.07 | 0.98 → 0.98 | 0.98 → 1.05 |

[results.txt](results.txt) has rates, CPU, latency, ranges and blocks won.
Blocks vary by 10% or more, so treat small differences as noise.

## What is still slower

- Messages of 1 MiB trail Tonic here. A [later change](../large-messages-20270101/README.md)
  fixed that for concurrent streams. With both ends native, replies
  also trail the old build in each run: 0.88 against 0.94 here.
- Uploading 64 KiB messages to a Tonic server is level with Tonic. The old
  client led by 9%, in several runs.
- A Tonic client reading 64 KiB messages from our server is level.
- 32 calls to a Tonic server lost every block here (0.88). Two earlier builds
  measured 1.10 and 1.03, and the old client also varied.

## Rejected

- Two 64 KiB messages in one DATA frame: 0.87 against 0.94 without it.
- Send queues of 256 or 512 KiB: no faster, and slower for 32 uploads.
- Marks of 256 KiB (no better) and 512 KiB (worse).
- Raising the mark for any fast reader. Peers that wait for a reply then met
  the timer, and unary calls of 64 KiB fell to 0.88 of the old build. The mark
  now needs eight fast reads for each write other than a window update.

## Replay

Build `rpc-bench` at both revisions, then run on an idle host with four CPUs.
Cells are `shape:messages:bytes:calls:connections:tls`.

```sh
python3 docs/evidence/bulk-data-20261231/matrix.py "$before" "$before" 8 0.4 \
    server_stream:64:65536:4:1:0,client_stream:64:65536:4:1:0 \
    "tonic=tonic/prost/tonic/prost,client=native/prost/tonic/prost::$after,server=tonic/prost/native/prost:$after"
```
