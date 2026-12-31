# Tonic with pbrs, Prost and fast Prost messages

Tonic 0.14.11 is the client and the server in every row. Only the messages
and their codec change. Handlers read every request field and build a new
reply. The client builds every request and reads every reply field.

- **prost** is `tonic_prost::ProstCodec`. **control** is the same codec again.
- **fast** is `FastProstCodec` on the same Prost structs, at `cb31e161`.
- **pbrs** is `ProtobufCodec`. **before** is that adapter at `f34f94cc`,
  running on the current pbrs crate.
- **raw** copies ready-made bytes of the same size. No codec can beat it.

## Calls over loopback

One CPU serves 256 calls in flight on 16 connections, from three client CPUs.
Values are medians of 20 blocks. Ratios are paired by block against Prost.

| Shape | Codec | Calls/s | vs Prost | Blocks won | Server CPU µs | Client CPU µs | p50 ms | p99 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Tiny | prost | 112,797 | 1.00× |  | 8.8 | 22.4 | 2.2 | 3.8 |
|  | control | 113,028 | 1.00× | 10/20 | 8.7 | 22.3 | 2.2 | 3.8 |
|  | fast | 114,369 | 1.01× | 13/20 | 8.6 | 22.1 | 2.2 | 3.8 |
|  | pbrs | 115,200 | 1.01× | 16/20 | 8.5 | 22.2 | 2.2 | 3.8 |
|  | before | 114,026 | 1.01× | 15/20 | 8.6 | 22.3 | 2.2 | 3.9 |
|  | raw | 117,025 | 1.03× | 17/20 | 8.4 | 21.7 | 2.1 | 3.8 |
| Typical | prost | 64,206 | 1.00× |  | 15.5 | 37.6 | 4.0 | 5.4 |
|  | control | 64,162 | 1.00× | 10/20 | 15.5 | 37.4 | 4.0 | 5.5 |
|  | fast | 68,839 | 1.07× | 19/20 | 14.5 | 35.7 | 3.7 | 5.2 |
|  | pbrs | 72,606 | 1.13× | 19/20 | 13.7 | 33.9 | 3.5 | 5.0 |
|  | before | 73,263 | 1.14× | 20/20 | 13.6 | 33.8 | 3.5 | 4.8 |
|  | raw | 88,367 | 1.38× | 20/20 | 11.3 | 28.1 | 2.9 | 4.0 |
| 100 records | prost | 23,932 | 1.00× |  | 36.7 | 96.9 | 10.4 | 20.3 |
|  | control | 23,932 | 1.01× | 12/20 | 36.8 | 96.6 | 10.3 | 20.0 |
|  | fast | 32,597 | 1.36× | 20/20 | 30.4 | 62.4 | 7.8 | 11.0 |
|  | pbrs | 40,039 | 1.67× | 20/20 | 24.8 | 50.9 | 6.4 | 8.8 |
|  | before | 40,225 | 1.68× | 20/20 | 24.7 | 50.4 | 6.4 | 8.6 |
|  | raw | 81,513 | 3.41× | 20/20 | 12.2 | 29.6 | 3.1 | 4.3 |
| 1,024 integers | prost | 32,536 | 1.00× |  | 30.6 | 59.6 | 7.8 | 11.0 |
|  | control | 32,573 | 1.00× | 9/20 | 30.6 | 59.3 | 7.8 | 11.0 |
|  | fast | 56,569 | 1.74× | 20/20 | 17.6 | 39.3 | 4.5 | 5.9 |
|  | pbrs | 47,949 | 1.47× | 20/20 | 20.7 | 44.5 | 5.3 | 7.3 |
|  | before | 47,461 | 1.46× | 20/20 | 21.0 | 44.5 | 5.3 | 7.2 |
|  | raw | 78,977 | 2.42× | 20/20 | 12.6 | 30.8 | 3.2 | 4.2 |
| 128 messages | prost | 31,861 | 1.00× |  | 31.3 | 62.7 | 8.0 | 9.9 |
|  | control | 31,928 | 1.01× | 11/20 | 31.2 | 62.7 | 8.0 | 10.1 |
|  | fast | 32,419 | 1.02× | 19/20 | 30.8 | 57.2 | 7.9 | 9.7 |
|  | pbrs | 31,054 | 0.98× | 3/20 | 32.1 | 61.5 | 8.2 | 10.2 |
|  | before | 30,919 | 0.97× | 4/20 | 32.3 | 68.6 | 8.2 | 10.4 |
|  | raw | 35,966 | 1.13× | 19/20 | 27.7 | 52.0 | 7.1 | 8.8 |

`run.sh` keeps the server between 98% and 100% busy, except in the Prost list
rows. There it is 88% busy, so read server CPU instead.
Latency is mostly time spent waiting for the one busy CPU.
The control is within 1% of Prost in every median.

## How much of a call is the codec

Server CPU above raw is what a codec, the handler and its message can change.

| Shape | Prost | fast | pbrs |
| --- | ---: | ---: | ---: |
| Tiny | 0.4 µs (4%) | 0.2 µs (3%) | 0.2 µs (2%) |
| Typical | 4.2 µs (27%) | 3.2 µs (22%) | 2.4 µs (18%) |
| 100 records | 24.5 µs (67%) | 18.2 µs (60%) | 12.6 µs (51%) |
| 1,024 integers | 18.0 µs (59%) | 5.0 µs (28%) | 8.1 µs (39%) |
| 128 messages | 3.6 µs (12%) | 3.1 µs (10%) | 4.4 µs (14%) |

- **Tiny calls cannot show a codec.** Transport is 96% of the server's work.
  The 1% differences here are smaller than most services would notice.
- **pbrs loses the 128-message stream** by about 2% in calls per second.
  Building the reply costs 30 ns a message against 23 ns for Prost. Moving
  the larger pbrs struct through Tonic's stream probably costs more again.
- **pbrs loses packed integers to fast Prost.** The reply encodes slower.
- The stream reply comes from an iterator, so Tonic packs many messages into
  each write. A channel that wakes per message would hide the codec further.

pbrs strings are read here as bytes. `ProtoStr::to_str` checks UTF-8 again,
which a service that needs `&str` pays on top. Prost does not.

## Codec work alone

`EncodeBody` and `Streaming` run without a socket. Values are median ns.
`server` decodes, reads, builds and encodes. All steps are in
`codec-messages.csv` and `codec-bulk.csv`.

| Shape | Step | raw | Prost | fast | before | pbrs |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Tiny | `request_decode` | 298 | 287 | 275 | 361 | 305 |
|  | `server` | 513 | 530 | 522 | 642 | 576 |
|  | `reply_build_encode` | 216 | 226 | 232 | 226 | 227 |
|  | `reply_decode_read` | 294 | 283 | 276 | 364 | 312 |
| Typical | `request_decode` | 308 | 1,777 | 1,106 | 987 | 890 |
|  | `server` | 516 | 3,278 | 2,418 | 2,309 | 2,159 |
|  | `reply_build_encode` | 221 | 1,145 | 1,000 | 947 | 964 |
|  | `reply_decode_read` | 304 | 1,817 | 1,117 | 1,318 | 1,160 |
| 100 records | `request_decode` | 286 | 297 | 267 | 403 | 302 |
|  | `server` | 556 | 15,454 | 11,591 | 10,867 | 10,883 |
|  | `reply_build_encode` | 270 | 15,366 | 11,342 | 10,429 | 10,446 |
|  | `reply_decode_read` | 342 | 29,107 | 13,630 | 12,708 | 13,350 |
| 1,024 integers | `request_decode` | 299 | 8,608 | 2,096 | 487 | 389 |
|  | `server` | 573 | 15,722 | 4,983 | 7,974 | 7,916 |
|  | `reply_build_encode` | 259 | 6,896 | 2,838 | 5,845 | 5,889 |
|  | `reply_decode_read` | 306 | 8,575 | 2,016 | 1,646 | 1,567 |
| 128 messages | `request_decode` | 303 | 280 | 272 | 347 | 291 |
|  | `server` | 5,123 | 7,580 | 7,356 | 9,823 | 9,796 |
|  | `reply_build_encode` | 4,696 | 7,419 | 7,205 | 7,526 | 7,488 |
|  | `reply_decode_read` | 10,772 | 22,222 | 16,052 | 30,659 | 20,682 |

## Adapter changes

- **Parse messages below 4 KiB in place.** The decoder used to split Tonic's
  buffer into shared `Bytes` first. A 300 B request with one 24-byte string
  then kept Tonic's whole 8 KiB buffer alive. It now copies what it keeps.
- **Copy a final long string alone.** In the pbrs crate, a string that ends
  its message no longer copies the whole message as a parent.
- **Measure only what needs measuring.** Kernel and dynamic messages append
  one finished buffer, so asking for a length first walked them twice.

Change in time or CPU from before to now, so negative is better.

| Shape | Request decode alone | Reply decode and read alone | Server CPU per call | Client CPU per call |
| --- | ---: | ---: | ---: | ---: |
| Tiny | -16% | -14% | -1.0% (15/20 lower) | -0.8% (13/20 lower) |
| Typical | -10% | -12% | +0.8% (4/20 lower) | +0.3% (7/20 lower) |
| 100 records | -25% | +5% | +0.1% (9/20 lower) | +0.3% (8/20 lower) |
| 1,024 integers | -20% | -5% | -1.0% (15/20 lower) | -0.0% (10/20 lower) |
| 128 messages | -16% | -33% | -0.1% (11/20 lower) | -10.3% (20/20 lower) |

Inside a whole call only the streaming client gains clearly. The typical
call uses about 1% more server CPU, probably for the allocation that holds
the copy. That is the price of not holding the 8 KiB buffer.

The before arm shares the pbrs crate, so it also has the string change. Two
earlier builds, alternated three times, isolate it ([builds](builds)): the
client decoded 128 messages in 25.3 µs without it and 21.0 µs with it. The
old adapter took 31 µs in both.

[kernel.csv](kernel.csv) times messages generated by Google's Rust plugin and
dynamic messages.

| Case | Bytes | Before ns [quartiles] | Now ns [quartiles] |
| --- | ---: | ---: | ---: |
| kernel encode | 99 | 844 [839-849] | 718 [714-725] |
| kernel decode | 99 | 1113 [744-1143] | 433 [299-437] |
| dynamic encode | 99 | 659 [658-662] | 553 [550-555] |
| kernel encode | 993 | 1073 [1064-1081] | 844 [831-855] |
| kernel decode | 993 | 1869 [1853-1885] | 674 [668-680] |
| dynamic encode | 993 | 2521 [2511-2556] | 2180 [2172-2214] |
| kernel encode | 66,933 | 264337 [254979-279619] | 247219 [244210-256895] |
| kernel decode | 66,933 | 122607 [121834-123228] | 122683 [121514-123893] |
| dynamic encode | 66,933 | 179956 [178600-181194] | 156187 [153995-158357] |

### Suspects that did not hold

- Generated messages cache their length, so the second length read is free.
- Per-byte writes through `EncodeBuf` are inlined. A raw-pointer writer into
  reserved space cut build and encode time by about 3% on the typical and
  stream replies and by nothing on tiny ones, so it was dropped.

## Instructions and allocations

Counts are user-space only, so they leave out the kernel's share of a call.
Instructions come from callgrind and carry about ±150 of startup noise.
Allocations are server allocator calls per RPC, reallocations included.

| Shape | Codec | Server instructions | Server allocations | Client allocations |
| --- | --- | ---: | ---: | ---: |
| Tiny | prost | 51,072 | 35 | 33 |
|  | fast | 49,385 | 35 | 33 |
|  | pbrs | 49,532 | 33 | 31 |
|  | before | 49,055 | 33 | 31 |
|  | raw | 48,665 | 33 | 31 |
| Typical | prost | 80,355 | 74 | 72 |
|  | fast | 71,536 | 74 | 72 |
|  | pbrs | 64,625 | 52 | 50 |
|  | before | 64,369 | 50 | 48 |
|  | raw | 50,199 | 33 | 31 |
| 100 records | prost | 244,824 | 336 | 340 |
|  | fast | 212,058 | 336 | 335 |
|  | pbrs | 138,433 | 61 | 87 |
|  | before | 139,195 | 61 | 86 |
|  | raw | 50,750 | 33 | 32 |
| 1,024 integers | prost | 256,331 | 43 | 41 |
|  | fast | 154,765 | 35 | 33 |
|  | pbrs | 163,158 | 41 | 47 |
|  | before | 162,254 | 40 | 46 |
|  | raw | 50,644 | 33 | 31 |
| 128 messages | prost | 172,477 | 293 | 289 |
|  | fast | 166,689 | 293 | 289 |
|  | pbrs | 170,671 | 164 | 160 |
|  | before | 170,238 | 164 | 32 |
|  | raw | 88,849 | 36 | 32 |

## Replay

The host was a shared four-CPU Linux VM (Xeon, 2.1 GHz). It exposes no
hardware counters. `protoc` 35.1 generated the messages.

```sh
cd rpc-bench/tonic-codec
cargo build --release
evidence=../../docs/evidence/tonic-codec-20261231
bench=target/release/tonic-codec-bench
sh $evidence/run.sh $bench out
python3 $evidence/summary.py rpc out/rpc-*.csv
python3 $evidence/summary.py codec out/codec-*.csv
python3 $evidence/instructions.py $bench rpc
python3 $evidence/instructions.py $bench codec
cargo run --release --features allocation-counts --target-dir target/alloc -- allocations 1000
cd $evidence/kernel
protoc -I../../../../proto --descriptor_set_out=person.fds person.proto
taskset -c 1 cargo run --release -- person.fds
```
