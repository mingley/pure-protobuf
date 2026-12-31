# Tonic with pbrs, Prost and fast Prost messages

Tonic 0.14.11 is the client and the server in every row. Only the messages
and their codec change. Handlers read every request field and build a new
reply. The client builds every request and reads every reply field.

- **prost** is `tonic_prost::ProstCodec`. **control** is the same codec again.
- **fast** is `FastProstCodec` on the same Prost structs, at `936cabf2`, like everything
  else here unless noted.
- **pbrs** is `ProtobufCodec`. **before** is that adapter at `f34f94cc`,
  running on the current pbrs crate.
- **raw** copies ready-made bytes of the same size. No codec can beat it.

## Calls over loopback

One CPU serves 256 calls in flight on 16 connections, from three client CPUs.
Values are medians of 20 blocks. Ratios are paired by block against Prost.

| Shape | Codec | Calls/s | vs Prost | Blocks won | Server CPU µs | Client CPU µs | p50 ms | p99 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Tiny | prost | 113,365 | 1.00× |  | 8.7 | 22.2 | 2.2 | 3.8 |
|  | control | 113,345 | 1.00× | 9/20 | 8.7 | 22.2 | 2.2 | 3.9 |
|  | fast | 114,599 | 1.02× | 16/20 | 8.6 | 22.0 | 2.2 | 3.8 |
|  | pbrs | 115,892 | 1.02× | 17/20 | 8.5 | 21.9 | 2.2 | 3.8 |
|  | before | 113,414 | 1.01× | 12/20 | 8.7 | 22.3 | 2.2 | 3.9 |
|  | raw | 115,984 | 1.02× | 14/20 | 8.4 | 21.9 | 2.2 | 3.8 |
| Typical | prost | 64,861 | 1.00× |  | 15.3 | 37.3 | 3.9 | 5.4 |
|  | control | 64,818 | 1.00× | 10/20 | 15.4 | 37.3 | 3.9 | 5.4 |
|  | fast | 68,044 | 1.06× | 18/20 | 14.6 | 35.6 | 3.7 | 5.2 |
|  | pbrs | 75,152 | 1.16× | 20/20 | 13.2 | 32.9 | 3.4 | 4.8 |
|  | before | 75,032 | 1.16× | 20/20 | 13.3 | 33.0 | 3.4 | 4.7 |
|  | raw | 89,492 | 1.38× | 20/20 | 11.1 | 27.7 | 2.8 | 3.9 |
| 100 records | prost | 23,825 | 1.00× |  | 37.6 | 96.7 | 10.4 | 20.2 |
|  | control | 24,099 | 1.01× | 15/20 | 37.5 | 95.8 | 10.2 | 20.2 |
|  | fast | 32,597 | 1.36× | 18/20 | 30.4 | 62.5 | 7.8 | 11.1 |
|  | pbrs | 44,251 | 1.86× | 20/20 | 22.5 | 49.4 | 5.7 | 8.0 |
|  | before | 43,714 | 1.81× | 20/20 | 22.8 | 49.4 | 5.8 | 8.0 |
|  | raw | 82,022 | 3.46× | 20/20 | 12.2 | 29.4 | 3.1 | 4.2 |
| 1,024 integers | prost | 32,499 | 1.00× |  | 30.6 | 59.5 | 7.8 | 11.0 |
|  | control | 32,608 | 1.00× | 11/20 | 30.5 | 59.2 | 7.8 | 11.0 |
|  | fast | 56,833 | 1.75× | 20/20 | 17.5 | 38.8 | 4.5 | 5.9 |
|  | pbrs | 47,055 | 1.45× | 20/20 | 21.2 | 44.9 | 5.4 | 7.4 |
|  | before | 46,520 | 1.43× | 20/20 | 21.4 | 44.9 | 5.4 | 7.3 |
|  | raw | 79,263 | 2.44× | 20/20 | 12.6 | 30.7 | 3.2 | 4.2 |
| 128 messages | prost | 31,972 | 1.00× |  | 31.1 | 62.2 | 8.0 | 10.0 |
|  | control | 31,838 | 1.00× | 10/20 | 31.3 | 62.3 | 8.0 | 9.8 |
|  | fast | 33,476 | 1.04× | 20/20 | 29.8 | 55.9 | 7.6 | 9.4 |
|  | pbrs | 32,353 | 1.02× | 16/20 | 30.8 | 59.2 | 7.8 | 9.6 |
|  | before | 32,386 | 1.02× | 13/20 | 30.8 | 64.0 | 7.9 | 9.7 |
|  | raw | 36,321 | 1.14× | 19/20 | 27.5 | 52.4 | 7.0 | 8.7 |

`run.sh` keeps the server between 98% and 100% busy, except in the Prost list
rows. There it is 90% busy, so read server CPU instead.
Latency is mostly time spent waiting for the one busy CPU.
The control is within 1.5% of Prost in every median.

## How much of a call is the codec

Server CPU above raw is what a codec, the handler and its message can change.

| Shape | Prost | fast | pbrs |
| --- | ---: | ---: | ---: |
| Tiny | 0.3 µs (3%) | 0.1 µs (2%) | 0.0 µs (1%) |
| Typical | 4.2 µs (27%) | 3.4 µs (24%) | 2.1 µs (16%) |
| 100 records | 25.5 µs (68%) | 18.3 µs (60%) | 10.3 µs (46%) |
| 1,024 integers | 18.0 µs (59%) | 4.9 µs (28%) | 8.6 µs (41%) |
| 128 messages | 3.7 µs (12%) | 2.3 µs (8%) | 3.3 µs (11%) |

- **Tiny calls cannot show a codec.** Transport is 96% of the server's work.
  The 1% differences here are smaller than most services would notice.
- **The 128-message stream barely moves.** pbrs gained about 2% and won 16 of
  20 blocks. Building the reply costs 24 ns a message against 22 ns for Prost.
  Before pbrs got [faster small builds](../small-builds-20261231/) it lost
  this row by 2%.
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
| Tiny | `request_decode` | 283 | 280 | 279 | 344 | 295 |
|  | `server` | 495 | 498 | 481 | 600 | 532 |
|  | `reply_build_encode` | 200 | 222 | 208 | 210 | 211 |
|  | `reply_decode_read` | 276 | 279 | 278 | 347 | 296 |
| Typical | `request_decode` | 288 | 1,750 | 1,107 | 888 | 809 |
|  | `server` | 504 | 3,236 | 2,407 | 2,073 | 1,904 |
|  | `reply_build_encode` | 207 | 1,095 | 955 | 813 | 812 |
|  | `reply_decode_read` | 280 | 1,772 | 1,134 | 1,198 | 1,070 |
| 100 records | `request_decode` | 284 | 288 | 280 | 373 | 288 |
|  | `server` | 551 | 15,850 | 11,642 | 9,011 | 8,714 |
|  | `reply_build_encode` | 271 | 15,482 | 11,229 | 8,406 | 8,230 |
|  | `reply_decode_read` | 326 | 27,672 | 13,490 | 12,110 | 12,085 |
| 1,024 integers | `request_decode` | 297 | 8,673 | 2,088 | 481 | 392 |
|  | `server` | 567 | 15,788 | 4,946 | 8,160 | 8,024 |
|  | `reply_build_encode` | 248 | 6,899 | 2,821 | 6,217 | 6,290 |
|  | `reply_decode_read` | 299 | 8,613 | 2,018 | 1,659 | 1,578 |
| 128 messages | `request_decode` | 299 | 274 | 266 | 317 | 278 |
|  | `server` | 5,181 | 7,819 | 5,929 | 8,287 | 8,155 |
|  | `reply_build_encode` | 4,806 | 7,513 | 5,626 | 7,260 | 7,308 |
|  | `reply_decode_read` | 9,999 | 21,191 | 14,124 | 26,867 | 18,927 |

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
| Tiny | -14% | -15% | -1.6% (17/20 lower) | -1.4% (17/20 lower) |
| Typical | -9% | -11% | -0.4% (14/20 lower) | -0.5% (15/20 lower) |
| 100 records | -23% | -0% | -1.4% (16/20 lower) | -0.0% (10/20 lower) |
| 1,024 integers | -19% | -5% | -0.4% (12/20 lower) | -0.1% (10/20 lower) |
| 128 messages | -12% | -30% | -0.6% (13/20 lower) | -8.0% (20/20 lower) |

Inside a whole call only the streaming client gains clearly. The other rows
move by less than 2%. What the change buys there is memory, because a small
message no longer holds an 8 KiB buffer.

The before arm shares the pbrs crate, so it also has the string change. Two
earlier builds, alternated three times, isolate it ([builds](builds)): the
client decoded 128 messages in 25.3 µs without it and 21.0 µs with it. The
old adapter took 31 µs in both.

These rows were recorded at `68edd4a5`, before the merge. [kernel.csv](kernel.csv) times messages generated by Google's Rust plugin and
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
| Tiny | prost | 50,241 | 35 | 33 |
|  | fast | 49,529 | 35 | 33 |
|  | pbrs | 49,720 | 33 | 31 |
|  | before | 49,083 | 33 | 31 |
|  | raw | 48,688 | 33 | 31 |
| Typical | prost | 79,972 | 74 | 72 |
|  | fast | 71,410 | 74 | 72 |
|  | pbrs | 63,479 | 50 | 48 |
|  | before | 63,186 | 48 | 46 |
|  | raw | 49,582 | 33 | 31 |
| 100 records | prost | 244,490 | 336 | 340 |
|  | fast | 212,388 | 336 | 335 |
|  | pbrs | 139,698 | 60 | 86 |
|  | before | 139,680 | 60 | 85 |
|  | raw | 51,452 | 33 | 32 |
| 1,024 integers | prost | 255,930 | 43 | 41 |
|  | fast | 154,894 | 35 | 33 |
|  | pbrs | 164,540 | 40 | 46 |
|  | before | 162,317 | 39 | 45 |
|  | raw | 50,832 | 33 | 31 |
| 128 messages | prost | 174,245 | 293 | 289 |
|  | fast | 159,404 | 293 | 289 |
|  | pbrs | 167,809 | 164 | 160 |
|  | before | 167,517 | 164 | 32 |
|  | raw | 89,729 | 36 | 32 |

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
