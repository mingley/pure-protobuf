# What shrank the unary call?

**December 16, 2026 · CL-09j · local dev-loop · both changes held**

With a single TLS request in flight, neither change won more than two
of four throughput pairs against [the original client](https://github.com/mingley/pure-protobuf/commit/b4c4ea10127cd63f580805c17abc98e2726a3b96).
Each reduced the memory requested by an unpolled call. Both increased
paired median CPU per request and p99 latency in these samples.

| Change | Bytes at construction | Deadline race bytes | Rate | p99 | Client CPU/call | Tonic rate control |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [Original](base.layout) | 5,176 | 2,088 | 1 | 1 | 1 | 1 |
| [Remove the forwarder](wrapper.patch) | 4,816 | 2,088 | 1.057× | 1.022× | 1.040× | 0.994× |
| [Pin the response](pin.patch) | 4,240 | 200 | 0.954× | 1.033× | 1.049× | 0.978× |

Ratios are medians of trial / original in matched blocks. Higher rate
is better. Lower latency and CPU are better. Each executable also ran
the unchanged Tonic 0.14.9 client. Each experiment used its own server
process, so compare each row with its own baseline.

The generated stub and direct channel each made one allocation in all
64 warmed construction checks per input, with zero or 54 bytes and with
or without a timeout. [Original](base.size) · [Forwarder removed](wrapper.size)
· [Response pinned](pin.size). The deadline race is separate. The
[forwarder](wrapper.layout) and [pin](pin.layout) builds used the same
poll entry stacks as the original. These sizes cannot establish peak stack.

## Network check

The SX client verified [403,620 replies](tls-wrapper/rows.jsonl) in the
first experiment and [436,253](tls-pin/rows.jsonl) in the second. Each
had zero errors and zero additional cgroup throttles. Each schedule used
one client CPU and a persistent grpc-go 1.85.0 server on three CPUs.
Every driver and build combination took each position once in four
balanced blocks. The 54-byte unary exchanges ran for two seconds after
half a second of warmup. No deadline was set.

The [earlier combined patch](../README.md#does-the-tls-loss-also-affect-tonic)
lost 7/8 throughput pairs across two comparisons. Four pairs per isolated
change on one shared host cannot assign that loss to either change.
CL-09i remains open for independent servers, plaintext and concurrency
controls, cancellation, peak stack, memory after drain, and comparisons
at matched offered load and shared p99 and error limits.

## Replay

From the repository root, check the saved replies and paired ratios with
Python 3.11 or newer. The [first](tls-wrapper/inputs.json) and
[second](tls-pin/inputs.json) manifests pin the same original executable,
peer and payload. The checker allows local binary rebuilds and verifies
the fixture, method, tags, timing schedule, requests and errors.

```bash
bash docs/evidence/cl-09i/split/replay.sh
```

To rebuild, follow the [Linux build prerequisites](../running.md#build-and-inspect-the-two-clients).
Use a new output path, three server CPUs and one separate client CPU.
The script uses one scratch source tree, restoring the original unary
file before applying each patch.

```bash
unset GOMAXPROCS LD_PRELOAD BENCH_ALLOC_FILE
SCPU=0,1,2 CCPU=3 bash docs/evidence/cl-09i/split/replay.sh "$(mktemp -d)/run"
```
