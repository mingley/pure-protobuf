# Gather server output across ready streams

A stream that finishes a reply wakes its connection, and Tokio runs that
connection next. On a busy worker every reply was written alone while
other ready streams waited in the run queue. The server now gives those
streams one scheduler turn before writing. The turn never waits for new
input. After a turn that adds no output, the connection skips
1, 3, 7, 15 and then 31 writes before trying again.

Tonic is the client in every row and Prost is the codec. Payloads are 1 KiB.
Before is cd51c093. The candidate is this change on a4c8ca2, which also
includes load balancer changes that the server does not run. This was a
shared four-CPU Linux host on loopback. Ratios are medians of paired blocks.

## One CPU for the server, 64 calls on four connections

| Workload | Before vs Tonic | Now vs Tonic | Server CPU per call, before → now |
| --- | ---: | ---: | ---: |
| 8 ping-pongs | 1.305× | 1.925× | 67.5 → 48.8 µs |
| 2 replies | 1.619× | 1.681× | 15.1 → 14.8 µs |
| 4 replies | 1.579× | 1.705× | 17.2 → 16.3 µs |
| Unary | 1.429× | 1.477× | 11.5 → 10.8 µs |
| 8 uploads | 1.030× | 1.010× | 14.1 → 15.2 µs |

The upload client limits that row, because the server used 75% of its CPU.

## Two CPUs per endpoint, 8 calls on one connection

| Workload | Now vs before | Blocks won |
| --- | ---: | ---: |
| 8 ping-pongs | 0.985× | 0/10 |
| 2 replies | 1.005× | 6/10 |
| 4 replies | 0.977× | 3/10 |
| Unary | 1.007× | 6/10 |
| 8 uploads | 1.007× | 7/10 |

Ping-pong pays about 1.5% when workers are idle, since nothing is left in
the run queue to gather. The four-reply loss is within its block spread of
0.89 to 1.02. Tonic and the previous server were level on ping-pong here
(Tonic 1.008×, 5/10), so this case still does not lead Tonic.

## Rejected

- Polling replies on the connection task cut short-stream CPU by about 25%
  but lost throughput with idle cores and on saturated ping-pongs.
- Polling the socket again before parking raised CPU without a clear gain.
- Skipping the first producer yield on bidi calls showed no repeatable gain.
- Requiring three or six joined frames per turn reached 1.25× and 1.07× on
  saturated ping-pongs, against 1.44× for one, and saved nothing when idle.

## Replay

Build `rpc-bench` at both revisions, then run from the repository root on an
idle host with CPUs 0 to 3. [results.txt](results.txt) has the medians and
ranges. Per-block samples were not kept.

```sh
cells=bidi:8,server_stream:2,server_stream:4,unary:1,client_stream:8
python3 docs/evidence/server-gather-20261231/compare.py saturated "$before" 6 0.8 $cells \
  tonic=tonic:"$before" base=native:"$before" gather=native:"$after"
python3 docs/evidence/server-gather-20261231/compare.py idle "$before" 10 0.6 $cells \
  base=native:"$before" gather=native:"$after" tonic=tonic:"$before"
```
