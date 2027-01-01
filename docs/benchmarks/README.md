# Benchmarks

How fast are `pbrs` and `pbrs-grpc` next to Prost, Tonic and Google's C
library? This page shows the results at a glance, including the losses. Every
number comes from raw samples committed in this repository.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/headline-dark.svg">
  <img src="charts/headline.svg" width="760" alt="Bar chart of typical speed. pbrs messages lead Prost clearly on parsing, reading and serializing, and slightly on building. pbrs-grpc leads Tonic on all four kinds of call.">
</picture>

**On this page:** [Messages vs Prost](#pbrs-messages-vs-prost) · [Inside Tonic](#inside-a-tonic-server) · [Google kernel vs C upb](#google-kernel-vs-c-upb) · [gRPC vs Tonic](#pbrs-grpc-vs-tonic) · [How we measure](#how-we-measure) · [Limits](#what-these-results-do-not-show) · [Reproduce](#check-it-yourself)

<a id="generated-rust"></a>

## pbrs messages vs Prost

**Messages you receive get cheaper. Some messages you build cost more.**
pbrs leads in 105 of 108 cases that start by parsing, and in 13 of 22 that
build a new message.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/protobuf-vs-prost-dark.svg">
  <img src="charts/protobuf-vs-prost.svg" width="760" alt="Bar chart of pbrs speed relative to Prost for five inputs. All parse, read and serialize cases are faster. Three of four builds are slower.">
</picture>

<!-- charts.py protobuf -->
| CPU ns per message | pbrs | Prost | pbrs speed |
| --- | ---: | ---: | ---: |
| One-field RPC message, parse and read | 28.3 | 50.0 | 1.75× |
| Full RPC message, parse and read | 826.6 | 1,132 | 1.37× |
| Full RPC message, parse and serialize | 822.2 | 1,391 | 1.69× |
| 128 RPC messages, parse and read | 83,261 | 122,841 | 1.47× |
| 256 packed `int32`, parse and read | 577.4 | 1,231 | 2.11× |
| 128 RPC messages, build and serialize | 87,788 | 93,931 | 1.08× |
| Full RPC message, build and serialize | 615.0 | 586.6 | 0.95× |
| One-field RPC message, build and serialize | 72.4 | 48.3 | 0.67× |
<!-- end -->

**Where we lose:** building small messages and lists of byte strings, by up to
1.6×, and handling an empty message. A [later change](../evidence/small-builds-20261231/)
fixed most of the small builds and is not in this table yet. Against C upb with
FASTTABLE, the same messages trail in 34 of 130 cases, including parsing lists of
records (0.55×). [All 130 cases and every loss](protobuf.md)

## Inside a Tonic server

This is what a Tonic service gains from changing its messages. Client and
server are Tonic in every row. **Prost, fast codec** keeps the Prost structs
and [changes only the build](../guides/tonic.md#keep-your-prost-messages).
**pbrs messages** [replace the structs](../guides/tonic.md#switch-to-pbrs-messages).

**The more message data in a call, the larger the gain.** Tiny calls are level,
because the transport does nearly all of their work.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/tonic-codecs-dark.svg">
  <img src="charts/tonic-codecs.svg" width="760" alt="Bar chart of calls per second in one Tonic server, relative to its Prost codec, for the fast Prost codec and for pbrs messages. Tiny calls are level. Calls with many records or integers gain the most. The chart also shows the limit that no codec can pass.">
</picture>

<!-- charts.py tonic -->
| Calls per second | Prost | Prost, fast codec | pbrs messages | Server CPU µs per call |
| --- | ---: | ---: | ---: | ---: |
| Tiny call: an ID and a name | 113,365 | 114,599 (1.02×) | 115,892 (1.02×) | 8.7 / 8.6 / 8.5 |
| Typical order, nested fields | 64,861 | 68,044 (1.06×) | 75,152 (1.16×) | 15.3 / 14.6 / 13.2 |
| Reply with 100 records | 23,825 | 32,597 (1.36×) | 44,251 (1.86×) | 37.6 / 30.4 / 22.5 |
| 1,024 packed integers | 32,499 | 56,833 (1.75×) | 47,055 (1.45×) | 30.6 / 17.5 / 21.2 |
| Stream of 128 small messages | 31,972 | 33,476 (1.04×) | 32,353 (1.02×) | 31.1 / 29.8 / 30.8 |
<!-- end -->

The last column gives Prost, the fast codec and pbrs in that order.

**Where we lose:** pbrs messages gain only about 2% on a long stream of
small messages, and trail the fast Prost codec on packed integers.
[Latency, allocations and every step](../evidence/tonic-codec-20261231/)

<a id="google-wire-kernel"></a>

## Google kernel vs C upb

This is for programs that use Google's official Rust API. An experimental
pbrs kernel can replace [upb](https://github.com/protocolbuffers/protobuf/tree/main/upb),
the C library underneath. Each case is compared with the best of four C upb
builds: versions 35.1, 36.2 and the main branch, with their fast parser.

**Parsing, forwarding and copying are faster. Rewriting a whole message is
often slower.**

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/kernel-vs-upb-dark.svg">
  <img src="charts/kernel-vs-upb.svg" width="760" alt="Dot plot of 310 kernel cases against C upb by operation. Parsing, writing and copying mostly favor pbrs. Scanning lists, reading through mutable access and editing every part mostly favor C upb.">
</picture>

<!-- charts.py kernel -->
| CPU ns per operation | pbrs kernel | C upb | pbrs speed |
| --- | ---: | ---: | ---: |
| GoogleMessage2, parse and forward | 428.0 | 1,723 | 3.89× |
| GoogleMessage2, edit one field | 585.1 | 2,233 | 3.23× |
| GoogleMessage1, edit every part | 1,882 | 1,946 | 1.05× |
| GoogleMessage2, edit every part | 2,197 | 1,914 | 0.83× |
| gRPC request, edit one field | 251.4 | 488.6 | 1.95× |
| gRPC response, edit a child | 241.7 | 173.6 | 0.71× |
| 4-byte gRPC request, edit every part | 719.4 | 360.0 | 0.51× |
<!-- end -->

**Where we lose:** all 22 scans of a parsed list, eight of ten cases that
change every part, nine of ten that read one field through mutable access,
and edits of tiny messages and short lists. Clones win by the most because
pbrs shares the data and upb copies it. Without the 94 clone cases, pbrs
leads 160 of 216. Building a reply takes
[three times as long](../evidence/kernel-newer-upb-20261231/) as in C, and a fully changed
message holds 1.6 to 7 times the memory. When C reuses one memory block for every message, pbrs leads
234 of 310 instead of 250. [Full tables](google-kernel.md) ·
[Every loss and its cause](../evidence/kernel-peers-20261231/#what-c-upb-still-wins)

<a id="grpc-with-the-same-codec"></a>

## pbrs-grpc vs Tonic

Both stacks send Prost messages here, so the difference is the gRPC client
and server.

**pbrs-grpc completed more calls per second in all nine workloads.** Unary
calls and 8 uploads ran about twice as fast. pbrs-grpc won every block of every
workload. Most of the unary gain comes from the client: at one call in flight,
changing only the client gave 1.64× and only the server 1.01×.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/grpc-vs-tonic-dark.svg">
  <img src="charts/grpc-vs-tonic.svg" width="760" alt="Dot plot of pbrs-grpc throughput relative to Tonic for nine workloads. Every block of every workload favors pbrs-grpc.">
</picture>

<!-- charts.py grpc -->
| Calls per second | pbrs-grpc | Tonic | pbrs-grpc speed |
| --- | ---: | ---: | ---: |
| Unary | 59,865 | 27,746 | 2.11× |
| 2 replies | 38,297 | 26,116 | 1.49× |
| 4 replies | 37,907 | 25,178 | 1.49× |
| 8 replies | 34,410 | 23,452 | 1.47× |
| 128 replies | 7,024 | 4,929 | 1.43× |
| 8 uploads | 49,961 | 24,552 | 1.98× |
| 128 uploads | 10,126 | 7,262 | 1.39× |
| 8 ping-pongs | 7,765 | 6,731 | 1.16× |
| 128 pipelined | 5,179 | 3,707 | 1.40× |
<!-- end -->

At the server's stream limit, a pbrs-grpc client also waited less for its
slowest first replies than a Tonic client did.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/grpc-first-reply-dark.svg">
  <img src="charts/grpc-first-reply.svg" width="760" alt="Bar chart of first-reply p99 for a pbrs-grpc client and a Tonic client against the same Tonic server. The pbrs-grpc client is lower in all four loads.">
</picture>

**Where we lose:** messages of 3 MiB trail over plaintext. With Tonic at the
other end, long ping-pong calls are level or up to 2% behind, and our client
trails on one upload of 64 KiB messages at a time (0.93×). Large messages over
TLS used to trail and [now lead by 11% to 38%](../evidence/tls-streams-20270101/README.md).
Plaintext streams of 1 MiB messages lost in the charts above and
[now lead by 12% to 14%](../evidence/mixed-ends-20270101/README.md#with-the-change-for-1-mib-messages).
[Every size, load and TLS](../evidence/endpoints-20261231/README.md) ·
[Full tables](grpc.md)

## How we measure

- **Same work.** Message builds get the same bytes and must agree on the
  result. gRPC builds exchange the same number and size of messages.
- **Paired runs.** Builds take turns within a block. We compare inside each
  block, then report the median of those ratios.
- **All the work.** Message times include freeing the memory. gRPC clients
  and servers run in separate processes on separate CPUs.
- **Optimized peers.** Everything is a release build. Peers are Prost 0.14.4 or
  0.14.6, Tonic 0.14.6 or 0.14.11, and C upb 35.1. Each study names its own.
- **Losses stay in.** The dot plots show every case in their study. Changes
  that did not pay off are in [experiments](experiments.md).

## What these results do not show

- **Your hardware.** All runs used shared x86-64 virtual machines. The newest
  message results come from one Intel host. AMD and Arm still need a run.
- **Small differences.** Identical gRPC builds differed by a median 11% to 17%
  in one study, and by 30% on unary calls in another. Treat gaps of that size
  as unproven.
- **Latency at a fixed request rate.** No scheduled run met our own
  [quality limits](../benchmark-contract.md), so we do not rank latency.
- **A network.** gRPC runs used plaintext loopback on one machine.

## Check it yourself

This recomputes every chart and table on this page. It needs only Python 3
and takes a few seconds.

```sh
git clone https://github.com/mingley/pure-protobuf && cd pure-protobuf
python3 docs/benchmarks/charts.py --check
```

To time unary calls on your own machine takes one build and about 15 seconds
of running. See [measure one result](running.md#measure-one-result).

## Next steps

- [Find a result by question](../benchmarks.md)
- Full tables: [messages](protobuf.md), [Google kernel](google-kernel.md) and [gRPC](grpc.md)
- [Every study with its raw data](../evidence/README.md)
- [What we want to speed up next](../gap-audit.md)
