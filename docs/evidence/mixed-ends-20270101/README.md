# One end ours, the other Tonic

Most users change one end at a time. These runs keep a Tonic client or server
and swap the other end. Two changes removed most of the losses in the
[earlier comparison](../endpoints-20261231/README.md).

**Large messages share a socket write.** A Tonic receiver that keeps up sleeps
between messages. Our sender wrote each 64 KiB message alone and paid to wake
it every time, so one write took about 45 µs instead of 30. Tonic's own sender
was slower to start, which left a backlog, and its receiver slept less.
Payloads already queued now share one vectored write, up to eight payloads or
about 512 KiB. Nothing waits for more, and messages under 48 KiB are still
written alone. A message over the peer's frame limit goes out as several DATA
frames in one write.

**Few streams no longer wait to share a write.** With idle cores,
[gathering](../server-gather-20261231/README.md) made ping-pongs run in step,
so each end sat idle while the other worked. The server now gathers only with
more than eight open streams.

## Results

Prost messages, two CPUs per endpoint, medians of eight paired blocks against
Tonic at both ends. In brackets are the blocks that beat Tonic. Before is
67e6b89. Load is calls in flight on one connection.

| Work | Size | Load | Server, before → now | Client, before → now | Both, before → now |
| --- | --- | --- | ---: | ---: | ---: |
| 64 replies | 64 KiB | 4 | 0.69 → **1.19×** (8/8) | 1.14 → 1.06× (4/8) | 1.26 → 1.33× (8/8) |
| 64 uploads | 64 KiB | 4 | 1.25 → 1.28× (8/8) | 0.75 → **1.58×** (8/8) | 1.14 → 1.63× (8/8) |
| 16 replies | 64 KiB | 32 | 0.91 → **1.53×** (8/8) | 1.13 → 0.96× (3/8) | 1.24 → 1.69× (8/8) |
| 16 uploads | 64 KiB | 32 | 1.67 → 1.66× (8/8) | 1.47 → **2.48×** (8/8) | 1.61 → 2.46× (8/8) |
| 16 replies | 64 KiB | 1 | 1.10 → 1.08× (8/8) | 1.32 → 1.30× (8/8) | 1.29 → 1.47× (8/8) |
| 16 uploads | 64 KiB | 1 | 1.05 → 1.04× (4/8) | 0.82 → 0.93× (3/8) | 0.85 → 0.98× (4/8) |
| 256 replies | 16 KiB | 4 | 1.30 → 1.27× (8/8) | 1.10 → 1.07× (7/8) | 1.46 → 1.44× (8/8) |
| 256 uploads | 16 KiB | 4 | 1.03 → 1.01× (5/8) | 1.20 → 1.15× (8/8) | 1.25 → 1.23× (8/8) |
| 8 replies | 1 MiB | 4 | 0.96 → 1.07× (7/8) | 0.99 → 0.99× (4/8) | 0.87 → 0.96× (1/8) |
| 8 uploads | 1 MiB | 4 | 0.96 → 0.96× (3/8) | 0.88 → 0.92× (0/8) | 0.89 → 0.89× (0/8) |
| 200 ping-pongs | 1 KiB | 4 | 0.96 → 1.00× (4/8) | 0.99 → 0.99× (4/8) | 1.05 → 1.10× (8/8) |
| 8 ping-pongs | 1 KiB | 8 | 1.02 → 1.03× (7/8) | 1.05 → 1.05× (6/8) | 1.10 → 1.14× (8/8) |
| 8 ping-pongs | 64 KiB | 4 | 1.01 → 1.02× (7/8) | 1.10 → 1.11× (8/8) | 1.13 → 1.15× (8/8) |
| 8 ping-pongs, TLS | 64 KiB | 4 | 1.03 → 1.00× (4/8) | 1.07 → 1.06× (7/8) | 1.14 → 1.12× (8/8) |
| Unary | 64 KiB | 16 | 1.11 → 1.18× (7/8) | 1.26 → 1.27× (8/8) | 1.40 → 1.49× (8/8) |
| Unary | 1 KiB | 8 | 1.01 → 1.03× (6/8) | 1.18 → 1.19× (8/8) | 2.00 → 2.50× (8/8) |
| 128 replies | 1 KiB | 8 | 1.27 → 1.34× (8/8) | 1.06 → 1.08× (8/8) | 1.48 → 1.56× (8/8) |
| 128 uploads | 1 KiB | 8 | 1.17 → 1.17× (7/8) | 1.01 → 1.01× (5/8) | 1.43 → 1.47× (8/8) |

Neither change touches a path that explains the jump for small unary calls or
the drop for a client reading replies, so treat those as noise between blocks.
Every block is in [samples.csv](samples.csv).

The benchmark lets Tonic accept 1 MiB frames. Tonic accepts 16 KiB unless told
otherwise, and with that limit 64 KiB replies from our server went from 0.97 to
1.07× (7/8) and uploads from our client from 0.98 to 1.10× (7/8). Those runs
used a local change to the benchmark and have no stored samples.

## Gathering with a Tonic client

Twelve blocks, 1 KiB messages. Before already has the shared writes.
Samples are in [gathering.csv](gathering.csv).

| Work | Load | Two server CPUs, before → now | One server CPU, before → now |
| --- | --- | ---: | ---: |
| 200 ping-pongs | 4 | 0.95 → 0.98× (2/12) | 1.06 → 1.08× (12/12) |
| 8 ping-pongs | 4 | 0.96 → 0.99× (5/12) | 1.05 → 1.05× (12/12) |
| 8 ping-pongs | 8 | 0.99 → 1.01× (9/12) | 1.07 → 1.07× (12/12) |
| 4 replies | 8 | 1.04 → 1.05× (12/12) | 1.12 → 1.09× (12/12) |
| 8 ping-pongs | 64 on 4 connections | 1.00 → 1.01× (8/12) | 1.86 → 1.79× (12/12) |

With both ends ours and two CPUs each, 200 ping-pongs went from 1.06 to 1.10×
(12/12). Four replies on a saturated CPU lose about 3%.

## With the change for 1 MiB messages

[Faster 1 MiB messages](../large-messages-20270101/README.md) were built
separately and merged afterwards. These eight blocks compare the merged build.
Before is the merge that [the first comparison](../endpoints-20261231/README.md)
measured. Samples are in [merged.csv](merged.csv).

| Work | Size | Load | Both, before → now | Our server | Our client |
| --- | --- | --- | ---: | ---: | ---: |
| 8 replies | 1 MiB | 4 | 0.90 → **1.14×** (8/8) | 1.07× (8/8) | 1.04× (8/8) |
| 8 uploads | 1 MiB | 4 | 0.92 → **1.12×** (8/8) | 1.13× (8/8) | 1.05× (7/8) |
| 64 replies | 64 KiB | 4 | 1.23 → 1.30× (7/8) | 1.30× (8/8) | 1.25× (5/8) |
| 64 uploads | 64 KiB | 4 | 1.21 → 1.55× (8/8) | 1.19× (6/8) | 1.58× (8/8) |
| 8 replies, TLS | 1 MiB | 4 | 0.93 → 1.00× (2/8) | 1.02× (7/8) | 1.11× (8/8) |
| 8 uploads, TLS | 1 MiB | 4 | 0.88 → 0.92× (0/8) | 1.19× (8/8) | 0.96× (1/8) |
| 64 replies, TLS | 64 KiB | 4 | 1.11 → 1.03× (7/8) | 1.04× (7/8) | 0.95× (1/8) |
| 64 uploads, TLS | 64 KiB | 4 | 1.04 → 1.03× (6/8) | 1.03× (5/8) | 1.01× (4/8) |
| 200 ping-pongs | 1 KiB | 4 | 1.06 → 1.09× (8/8) | 1.00× (3/8) | 0.98× (1/8) |
| 8 ping-pongs | 1 KiB | 8 | 1.12 → 1.13× (8/8) | 1.04× (8/8) | 1.05× (8/8) |
| Unary | 1 KiB | 8 | 2.04 → 2.55× (8/8) | 1.05× (8/8) | 1.21× (8/8) |
| 4 replies | 1 KiB | 8 | 1.44 → 1.44× (8/8) | 1.05× (7/8) | 1.22× (8/8) |
| 8 uploads | 1 KiB | 8 | 1.92 → 2.28× (8/8) | 1.09× (8/8) | 1.29× (8/8) |

Replies of 64 KiB over TLS got slower with both ends ours. Sharing a write
caused it, and a [later change](../tls-streams-20270101/README.md) fixed it.

## Still behind

- Calls of 200 ping-pongs are level with Tonic or up to 2% behind when only
  one end is ours.
- One upload at a time of 64 KiB messages trails with our client (0.93×).
- Over TLS, uploads of 1 MiB messages (0.92×) and our client on 64 KiB replies
  (0.95×) trail. The [later change](../tls-streams-20270101/README.md) puts
  both ahead.

## Rejected

- At most two, three or four payloads per write. Replies reached 0.77, 0.94
  and 0.99× of Tonic, and eight payloads 1.19×.
- Sharing writes for DATA of 32 KiB. Streams of 16 KiB replies lost 4 to 9%
  with eight payloads per write and up to 30% with two.

## Replay

Build `rpc-bench` at 67e6b89 and at this change, then run on an idle host with
CPUs 0 to 3. The method is the one in the
[earlier comparison](../endpoints-20261231/README.md#method).

```sh
n=native/prost t=tonic/prost
pairs=tonic=$t/$t,server_before=$t/$n:$before:$after,server_now=$t/$n:$after:$after
pairs=$pairs,client_before=$n/$t:$after:$before,client_now=$n/$t:$after:$after
python3 docs/evidence/endpoints-20261231/matrix.py "$after" "$after" 8 0.5 \
  server_stream:64:65536:4:1:0,client_stream:64:65536:4:1:0 "$pairs" csv=new.csv
```
