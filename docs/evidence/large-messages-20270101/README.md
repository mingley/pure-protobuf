# Streams of 1 MiB messages

A 1 MiB payload is a few bytes longer than 1 MiB once framed. It missed the
old 1 MiB DATA frame limit, and a 400 KiB send buffer cut replies into three
pieces. The reader then copied the pieces together and slept between them.
Each message also took fresh pages from the kernel. These changes remove that.

- `DEFAULT_MAX_FRAME_SIZE` is 1,088 KiB, so the message fits one DATA frame.
- A message of up to three send buffers, and at most one such frame, is
  queued whole into an empty queue.
- Encoders borrow output buffers of 256 KiB or more from the connection and
  return them when the last byte is written. At most 4 MiB stay free, and one
  buffer once no stream is open.
- Read buffers are reused for these frames too: up to four, about 4 MiB.
- Inside a large DATA frame, `SO_RCVLOWAT` follows the missing bytes, up to
  512 KiB. This needs plaintext, Linux and a fixed window of 1 MiB or more.
- Each message of a batched upload joins its short prefix and its large field
  in one DATA frame. They used to go out as two.

Payloads run over plaintext on one connection, with two CPUs per endpoint on a
shared four-CPU Linux host. Before is the lane's base with the earlier bulk
changes. Cells are median ratios to a Tonic client and server over 6 to 10
paired blocks, with blocks won in brackets.

| Workload, both ends ours | Before | Now |
| --- | ---: | ---: |
| 8 replies of 1 MiB, 4 calls | 0.84 (0/10) | 1.14 (10/10) |
| 8 uploads of 1 MiB, 4 calls | 0.88 (0/10) | 1.06 (10/10) |
| The same replies, generated code | 0.96 (3/8) | 1.21 (8/8) |
| The same uploads, generated code | 1.39 (8/8) | 1.49 (8/8) |
| 8 replies of 1 MiB, 1 call | 0.94 (0/6) | 0.93 (0/6) |
| 8 uploads of 1 MiB, 1 call | 0.88 (0/6) | 0.99 (2/6) |
| 8 replies of 1 MiB, 4 calls, TLS | 0.89 (0/6) | 0.95 (0/6) |
| 8 uploads of 1 MiB, 4 calls, TLS | 0.81 (0/6) | 0.88 (0/6) |
| 4 replies of 3 MiB, 4 calls | 0.82 (1/6) | 0.90 (1/6) |
| 4 uploads of 3 MiB, 4 calls | 0.73 (0/6) | 0.85 (0/6) |
| Unary 1 MiB, 4 calls | 0.86 (0/6) | 1.00 (3/6) |
| 64 replies of 64 KiB, 4 calls | 1.10 (7/8) | 1.16 (8/8) |
| 64 uploads of 64 KiB, 4 calls | 1.19 (7/8) | 1.23 (8/8) |
| 256 replies of 16 KiB, 4 calls | 1.44 (6/6) | 1.45 (6/6) |
| 256 uploads of 16 KiB, 4 calls | 1.21 (6/6) | 1.21 (6/6) |
| Unary 64 KiB, 16 calls | 1.39 (6/6) | 1.41 (6/6) |
| Unary 1 KiB, 16 calls | 2.07 (6/6) | 2.06 (6/6) |
| 8 ping-pongs of 1 KiB, 8 calls | 1.12 (6/6) | 1.10 (6/6) |
| 8 uploads of 1 KiB, 16 calls | 1.91 (6/6) | 1.95 (6/6) |

With one end ours and 8 messages of 1 MiB in 4 calls:

| End | Replies, before → now | Uploads, before → now |
| --- | ---: | ---: |
| Our server | 0.96 → 1.05 (5/8) | 0.94 → 1.05 (8/8) |
| Our client | 1.00 → 1.05 (6/8) | 0.89 → 0.98 (3/8) |

[results.txt](results.txt) has rates, CPU, latency and ranges. Separate runs of
the same cell differ by up to 7 points.

## What is still slower

- One call at a time, TLS and messages of 3 MiB trail Tonic. A
  [later change](../tls-streams-20270101/README.md) fixed TLS.
- Our client is level with Tonic's when uploading 1 MiB to a Tonic server.
- A new client reading 1 MiB replies from an old server gains nothing
  (0.89 against 0.87).

## Rejected

- Queuing the message whole without the larger frame: no gain alone.
- Marks of 128 KiB, 256 KiB and 1 MiB inside a frame. 512 KiB was the best.
- Reusing large read buffers by the last frame's size alone. A short DATA
  frame between large ones then made the decoder copy each large one, and
  generated uploads fell from 1.35 to 1.06. Short frames no longer set the
  size, and a buffer keeps 4 KiB of room for one.

## Replay

Use the script and command of the [64 KiB study](../bulk-data-20261231/README.md#replay)
with cells such as `server_stream:8:1048576:4:1:0`.
