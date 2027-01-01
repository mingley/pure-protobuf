# Large messages over TLS

Streams of 64 KiB and 1 MiB messages over TLS now beat Tonic with both ends
ours, by 11% to 38%. They were between 7% behind and 4% ahead. Three changes
did it. The TLS provider is the same as before, and the same as Tonic's here.

- **Smaller socket writes.** Each write now takes 48 KiB of plaintext, three
  full TLS records. It was 128 KiB. The peer can decrypt one piece while the
  next is encrypted.
- **Larger socket reads.** rustls reads at most 4 KiB at a time. During bulk
  input we now read up to 128 KiB ahead and hand it over from memory. A server
  that receives 1 MiB uploads went from 65 reads per MiB to 8. The buffer is
  freed as soon as the socket is empty.
- **Fewer wakeups.** The low-water mark that
  [plaintext connections](../bulk-data-20261231/README.md) use now works under
  TLS too. Without it a fast reader slept more often, and each wakeup cost a
  Tonic server more than it saved our client: 1 MiB replies fell to 0.95×.

## Results

Prost messages over TLS, one connection with four calls, two CPUs per
endpoint. Medians of eight paired blocks against Tonic at both ends. In
brackets are the blocks that beat Tonic. Before is 81d1514.
Samples are in [main.csv](main.csv).

| Work | Both ends ours, before → now | Our server | Our client |
| --- | ---: | ---: | ---: |
| 64 replies of 64 KiB | 1.04 → **1.25×** (7/8) | 1.02 → 1.02× (7/8) | 0.95 → 1.07× (8/8) |
| 64 uploads of 64 KiB | 1.01 → **1.11×** (8/8) | 1.01 → 1.13× (8/8) | 1.01 → 1.05× (6/8) |
| 8 replies of 1 MiB | 1.00 → **1.38×** (8/8) | 1.02 → 1.14× (8/8) | 1.08 → 1.10× (8/8) |
| 8 uploads of 1 MiB | 0.93 → **1.30×** (8/8) | 1.19 → 1.22× (8/8) | 0.98 → 1.12× (8/8) |

Other work with both ends ours. Samples are in [controls.csv](controls.csv).

| Work | Calls | Before → now |
| --- | ---: | ---: |
| 256 replies of 16 KiB | 4 | 1.12 → 1.48× (8/8) |
| 256 uploads of 16 KiB | 4 | 1.10 → 1.43× (8/8) |
| 4 replies of 3 MiB | 4 | 0.98 → 1.20× (8/8) |
| 4 uploads of 3 MiB | 4 | 0.86 → 1.05× (8/8) |
| 8 replies of 1 MiB | 1 | 1.06 → 1.19× (8/8) |
| 8 uploads of 1 MiB | 1 | 0.99 → 1.07× (8/8) |
| 16 uploads of 64 KiB | 1 | 0.86 → 0.98× (2/8) |
| 16 replies of 64 KiB | 32 | 0.95 → 1.08× (6/8) |
| 128 replies of 1 KiB | 8 | 1.41 → 1.51× (8/8) |
| 128 uploads of 1 KiB | 8 | 1.36 → 1.40× (8/8) |
| 8 ping-pongs of 64 KiB | 4 | 1.13 → 1.15× (8/8) |
| 8 ping-pongs of 1 KiB | 8 | 1.17 → 1.17× (8/8) |
| Unary 1 KiB | 8 | 2.43 → 2.43× (8/8) |
| Unary 64 KiB | 16 | 1.28 → 1.25× (8/8) |
| 64 replies of 64 KiB, plaintext | 4 | 1.23 → 1.22× (7/8) |
| 8 uploads of 1 MiB, plaintext | 4 | 1.12 → 1.13× (8/8) |

Plaintext connections run the same code as before.

## Why 64 KiB replies got slower

The drop seen in the [mixed comparison](../mixed-ends-20270101/README.md) is
real. Each row has both ends ours and 12 blocks, from [cause.csv](cause.csv).

| Build | Against Tonic |
| --- | ---: |
| First round of changes | 1.10× (10/12) |
| 7092893, right before the shared writes | 1.12× (12/12) |
| 8f0e18d, large messages share a write | 1.01× (9/12) |
| 81d1514, the merged second round | 1.04× (10/12) |

The sender causes it. An old server with a new client kept 1.10×, and a new
server with an old client had 1.04× ([ends.csv](ends.csv), 16 blocks). Sharing
a write filled the 128 KiB limit with two messages where one used to go out
alone. Turning sharing off for TLS gave 1.14×. The smaller write recovers more
and also helps messages of 1 MiB.

## The host's congestion control matters

This host uses BBR, which paces output even on loopback. Our runs fall into a
fast and a slow mode there, so single blocks of the same build differ by up to
40%. Uploads of 64 KiB vary the most: their medians ranged from 1.04 to 1.20×
between runs. With Reno in a private network namespace the modes disappear,
the old build already leads, and the change gains less ([reno.csv](reno.csv),
eight blocks, all won).

| Work, Reno | Before → now |
| --- | ---: |
| 64 replies of 64 KiB | 1.28 → 1.32× |
| 64 uploads of 64 KiB | 1.14 → 1.20× |
| 8 replies of 1 MiB | 1.14 → 1.22× |
| 8 uploads of 1 MiB | 1.07 → 1.17× |

## What is still slower

- One upload at a time of 64 KiB messages is level with Tonic or 2% behind.
- Unary calls of 64 KiB may have lost up to 3%. Their blocks overlap.
- Our server gains nothing on 64 KiB replies to a Tonic client (1.02×).
- User streams passed to `serve_with_incoming`, and custom client connectors,
  get the smaller writes and not the larger reads.

## Rejected

[sweeps.txt](sweeps.txt) has the numbers.

- Writes of 16 KiB and 32 KiB. Streams did as well with 32 KiB, and unary
  calls of 64 KiB fell from 1.31 to 1.16×.
- Writes of 64 KiB, which lost on 1 MiB messages.
- Larger writes for a single message and smaller ones for a queue. No gain
  over 48 KiB for everything.
- Reading ahead without smaller writes. No gain.
- Read-ahead of 32, 64 and 256 KiB. Smaller gained less, larger no more.
- Recognizing window updates before encryption, so that they do not count
  against the low-water mark. No gain.

## Replay

Build `rpc-bench` at 81d1514 and at this change, then run on an idle host with
CPUs 0 to 3. The method is the one in the
[earlier comparison](../endpoints-20261231/README.md#method).

```sh
n=native/prost t=tonic/prost
pairs=tonic=$t/$t,before=$n/$n:$before:$before,now=$n/$n:$after:$after
pairs=$pairs,server_now=$t/$n:$after:$after,client_now=$n/$t:$after:$after
python3 docs/evidence/endpoints-20261231/matrix.py "$after" "$after" 8 0.35 \
  server_stream:64:65536:4:1:1,client_stream:8:1048576:4:1:1 "$pairs" csv=new.csv
```
