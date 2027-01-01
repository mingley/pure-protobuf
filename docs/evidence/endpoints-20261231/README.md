# Both endpoints against Tonic

These runs compare a pbrs-grpc client and server with a Tonic client and
server after the December 31 changes to large streams, TLS and ping-pong.
Ratios are calls per second relative to Tonic within the same block. The
number in brackets counts the blocks that beat Tonic. Every block is in
[samples.csv](samples.csv) and [more.csv](more.csv).

## Nine common workloads

1 KiB messages, one connection, eight calls in flight, two CPUs per endpoint,
plaintext. **Prost** uses Prost messages on both stacks. **pbrs** uses
generated pbrs messages on our side.

| Work | Prost | pbrs |
| --- | ---: | ---: |
| Unary | 2.11× (6/6) | 2.07× (6/6) |
| 2 replies | 1.49× (6/6) | 1.39× (6/6) |
| 4 replies | 1.49× (6/6) | 1.41× (6/6) |
| 8 replies | 1.47× (6/6) | 1.33× (6/6) |
| 128 replies | 1.43× (6/6) | 1.26× (6/6) |
| 8 uploads | 1.98× (6/6) | 1.96× (6/6) |
| 128 uploads | 1.39× (6/6) | 1.36× (6/6) |
| 8 ping-pongs | 1.16× (6/6) | 1.11× (6/6) |
| 128 pipelined | 1.40× (6/6) | 1.33× (6/6) |

## Other sizes, loads and TLS

Prost messages everywhere. **Pair** changes both ends. **Server** keeps a
Tonic client and **client** keeps a Tonic server. Load is calls in flight and
connections. Both stacks use the same TLS provider, so these rows compare
transports and not encryption speed. Tonic with ring or aws-lc-rs encrypts
large messages faster than our default provider does.

| Work | Size | Load | TLS | Pair | Server | Client |
| --- | --- | --- | --- | ---: | ---: | ---: |
| Unary | 1 KiB | 1:1 | no | 1.96× (6/6) | 1.01× (4/6) | 1.64× (6/6) |
| Unary | 1 KiB | 256:4 | no | 2.38× (6/6) | 1.04× (4/6) | 2.15× (6/6) |
| Unary | 64 KiB | 16:1 | no | 1.58× (6/6) | 1.17× (6/6) | 1.31× (6/6) |
| 64 replies | 64 KiB | 4:1 | no | 1.13× (6/6) | 0.89× (1/6) | 1.09× (5/6) |
| 64 uploads | 64 KiB | 4:1 | no | 1.29× (6/6) | 1.19× (6/6) | 0.95× (2/6) |
| 8 replies | 1 MiB | 4:1 | no | 0.87× (0/6) | 0.93× (1/6) | 1.00× (3/6) |
| 8 uploads | 1 MiB | 4:1 | no | 0.93× (0/6) | 0.95× (2/6) | 0.95× (0/6) |
| 8 ping-pongs | 1 KiB | 1:1 | no | 1.70× (6/6) | 1.29× (6/6) | 1.27× (6/6) |
| 8 ping-pongs | 1 KiB | 64:4 | no | 1.28× (6/6) | 1.12× (6/6) | 1.13× (4/6) |
| 200 ping-pongs | 1 KiB | 4:1 | no | 1.02× (4/6) | 0.98× (2/6) | 1.02× (4/6) |
| Unary | 1 KiB | 64:4 | yes | 2.01× (6/6) | 1.04× (4/6) | 1.64× (6/6) |
| Unary | 64 KiB | 16:1 | yes | 1.31× (6/6) | 1.08× (6/6) | 1.26× (6/6) |
| 64 replies | 64 KiB | 4:1 | yes | 1.15× (6/6) | 1.01× (4/6) | 1.03× (5/6) |
| 64 uploads | 64 KiB | 4:1 | yes | 1.23× (6/6) | 1.10× (6/6) | 1.06× (5/6) |
| 8 ping-pongs | 1 KiB | 8:1 | yes | 1.23× (6/6) | 1.04× (6/6) | 1.10× (5/6) |
| 8 ping-pongs | 64 KiB | 4:1 | yes | 1.06× (6/6) | 0.97× (1/6) | 1.02× (3/6) |

## Where we lose

[Later changes](../mixed-ends-20270101/README.md) fixed the 64 KiB losses in
plaintext. These are the results from before.

- Streams of 1 MiB messages trail Tonic with both ends ours. Replies are level
  when only the client is ours. A [later change](../large-messages-20270101/README.md)
  fixed this for concurrent streams.
- With a Tonic client, our server trails on 64 KiB replies in plaintext, on
  long ping-pong calls and on 64 KiB ping-pongs over TLS.
- With a Tonic server, our client trails on 64 KiB uploads in plaintext.

## Method

One shared Linux host, an Intel Xeon at 2.1 GHz with four CPUs, on loopback.
Each endpoint is its own process. Blocks rotate and reverse the order of the
pairs, and swap the CPUs of client and server every second block. Tonic 0.14.6
and Prost 0.14.4. This is a closed loop, so it does not rank latency under a
fixed load. A second host has not repeated it.

## Replay

Build `rpc-bench` in release mode and copy the binary to `$bin`. Run from the
repository root on an idle host with CPUs 0 to 3.

```sh
dir=docs/evidence/endpoints-20261231
pairs=tonic=tonic/prost/tonic/prost,native=native/prost/native/prost,pbrs=native/pbrs/native/pbrs
cells=unary:1:1024:8:1:0,server_stream:4:1024:8:1:0,client_stream:8:1024:8:1:0,bidi:8:1024:8:1:0
python3 $dir/matrix.py "$bin" "$bin" 6 0.7 $cells $pairs csv=samples-new.csv
```

A cell is `shape:messages:payload:in flight:connections:tls`.
