# Keep light uploads on the connection task

An upload handler waits for DATA that its connection decodes. The server
moved every suspended handler to another task, so each batch woke a second
thread. A client-streaming call now stays on the connection task until its
polls have used 100 µs in total, then moves to its own task. A handler that
computes between messages therefore still runs in parallel. One long poll can
delay the connection once, as the first poll of any call already could.
Custom executors and single-worker runtimes are unaffected.

Tonic is the client in every row, with 1 KiB payloads and Prost unless noted.
Before is the same code with placement switched off at be2731d. Now is this
change on 06144383. This was a shared four-CPU Linux host on loopback.
Ratios are medians of paired blocks.

| Eight uploads per call | Before vs Tonic | Now vs Tonic | Blocks ahead of Tonic | Server CPU per call, before → now |
| --- | ---: | ---: | ---: | ---: |
| Two CPUs per endpoint, 8 calls | 0.975× | 1.107× | 10/10 | 43.0 → 20.3 µs |
| The same with generated pbrs | 0.959× | 1.090× | 5/6 | 42.2 → 18.8 µs |
| The same with 64 KiB payloads | 1.040× | 1.062× | 5/6 | 275 → 194 µs |
| One server CPU, 64 calls | 1.064× | 1.065× | 7/8 | 16.3 → 13.8 µs |

The client limits the last row. The server used 66% of its CPU.
Ping-pongs, unary calls and four-reply streams on one server CPU kept their
leads of 1.94×, 1.45× and 1.52×.

## Ping-pong with idle CPUs

Eight ping-pongs per call on one connection, two CPUs per endpoint. The last
column has [gathered writes](../server-gather-20261231/README.md) turned off.

| Calls in flight | Server vs Tonic | Blocks won | Without gathering |
| ---: | ---: | ---: | ---: |
| 1 | 1.151× | 8/8 | 1.154× |
| 2 | 1.072× | 8/8 | 1.085× |
| 4 | 1.000× | 4/8 | 1.011× |
| 8 | 1.011× | 13/24 | 1.009× |
| 16 | 1.007× | 5/8 | 1.011× |

From four calls up the server is level with Tonic within noise: single blocks
range from 0.84× to 1.17×. Thread wakeups set the pace there. The 1.5% cost
of gathering seen earlier did not repeat at eight calls. A loss of about 1%
at two calls cannot be ruled out. These rows ran before the final cleanup,
with experiment switches compiled in.

## Rejected

- Keeping bidi calls on the connection task reached 0.906× of the current
  placement with idle CPUs.
- Skipping gathering while a worker is parked cut the saturated ping-pong
  gain from 1.40× to 1.11× and gained nothing with idle CPUs.
- Gathering only frames queued by the connection's own thread gave no clear
  gain with idle CPUs.

## Replay

Build `rpc-bench` before and after, then run from the repository root on an
idle host with CPUs 0 to 3. [results.txt](results.txt) has the medians and
ranges. Set `IF` for calls in flight, `PB` for payload bytes and `CODEC` for the codec. Per-block
samples were not kept.

```sh
compare=docs/evidence/server-gather-20261231/compare.py
servers="tonic=tonic:$after before=native:$before now=native:$after"
python3 $compare idle "$before" 10 0.4 client_stream:8 $servers
python3 $compare saturated "$before" 8 0.5 client_stream:8 $servers
```
