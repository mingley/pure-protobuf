# Where is the first streamed reply delayed?

**RX-10f · December 16, 2026.** Profile the native server from reading a request to writing its response headers. With the default eight queue slots, that interval already had a higher p99 than Tonic in all four blocks. Another delay appeared between the headers and the first reply. Keep initial metadata delivery independent of the producer.

## First reply p99

Each cell shows **pbrs / Tonic** in microseconds, medians of four blocks. The native client always measures the first decoded reply. Only the final three columns use the server socket clock. Compare those percentiles independently.

| Queue slots | Client, socket observer off | Client, observer on | Read to headers | Headers to first reply | Read to first reply |
| --- | ---: | ---: | ---: | ---: | ---: |
| 8 | 958 / 431 | 1,159 / 395 | 671 / 194 | 189 / 80 | 910 / 222 |
| 1 | 430 / 495 | 421 / 460 | 181 / 265 | 240 / 73 | 295 / 274 |

With **eight slots**, pbrs took longer to first decode in 4/4 blocks both with and without the socket observer. The smallest gap without it was 2.4 µs. To split the delay on the same streams, take the 82 longest read-to-first-reply intervals per observed cell. Their mean read-to-headers and headers-to-reply times were 1,186 and 224 µs on pbrs versus 222 and 58 µs on Tonic, using medians across blocks. Headers and the first reply ended in different socket writes on 99.84% and 77.22% of streams respectively.

With **one slot**, pbrs reached headers sooner in all four blocks and took longer from headers to first reply in all four. The server read-to-first interval was longer on pbrs in three. The client saw pbrs first in three blocks per observer setting, with different exceptions. In the third block pbrs led by 87 µs with the socket observer off and trailed by 1,860 µs with it on. In the fourth it trailed by 319 µs with the observer off and led by 78 µs with it on.

**Sensitivity matters.** Paired changes in pbrs client first p99 with the socket observer ranged from −23% to +215% at depth eight and −50% to +430% at depth one. They include host variance. Keep the [published comparison](../grpc-endpoints-20261216/README.md#where-does-the-four-reply-gap-appear) separate. A useful next check would time the first poll of each admitted handler and its header submission in the [connection loop](../../../pbrs-grpc/src/server/connection.rs). This trace cannot attribute delay to a function, scheduling decision or codec.

## Check the measurement

The [32 cells](results.json.gz) used the SB-27r timing binary at [`a1ee165`](https://github.com/mingley/pure-protobuf/commit/a1ee1658e206f6ec5997f416bcd3e9e9a7368f5e). Both endpoints shared Linux CPUs 0–3 with two Tokio workers per process, one loopback connection, up to eight calls in flight and identity compression. Both servers spawn a producer for four 1 KiB Prost replies to one 1 KiB request. The pbrs client checks lengths, count and final status against Tonic 0.14.6 and pbrs. Both use Prost 0.14.4. Each fresh cell ran 8,192 calls without warmup. Four blocks balanced each peer and observer setting across all positions per queue depth. All 262,144 calls succeeded and cgroup throttle counts stayed flat.

The [observer](socket.c) timestamps successful socket calls on the loopback server, reads HTTP/2 frame headers and skips all bodies. It matches the stream ID at request END_STREAM, response HEADERS and the DATA frame completing the first reply. Each reply uses 1,035 DATA bytes including gRPC framing and two nested protobuf fields. Every stream must total 4,140 bytes and end with trailing HEADERS. Earlier frames can share a write with later replies. The socket interval excludes time before the read, client processing and decoding.

The samples store each observed stream in increasing odd stream ID order. Each row contains nanoseconds from read to headers, nanoseconds from headers to first reply, the write sequence number difference, two flags for IO thread changes (headers to reply, then read to headers), and the number of DATA frames. Those threads identify the connection driver only. For streams 1 and 3 the file also includes each frame's timestamp, IO sequence number, thread ordinal, type, flags and length. The [checker](report.py) rebuilds both rows, checks terminal accounting and prints all paired changes.

## Replay

From the repository root, run the first two commands to check the retained measurements. For a fresh run use the [SB-27r timing build](../grpc-endpoints-20261216/README.md#reproduce) at `a1ee165`, Linux x86-64, Python 3.12 and a C compiler. The [driver](delivery.py) verifies source, lockfiles and build metadata before and after capture. Add `--pilot` for one short block of 128 calls per cell.

```sh
dir=docs/evidence/rx-10f
python3 -B "$dir/test_delivery.py"
python3 -B "$dir/report.py"
taskset -c 0-3 python3 -B "$dir/delivery.py" \
    --source "$out/src" --build "$out/clock" --out "$out/socket.json.gz"
python3 -B "$dir/report.py" "$out/socket.json.gz"
```
