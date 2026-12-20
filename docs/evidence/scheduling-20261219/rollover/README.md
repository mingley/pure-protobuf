# Reusing the HTTP/2 read buffer after a shared rollover

[Regression](regression.patch) · [Disabled change](trial.patch) · [Decoder counters and CPU](frames.md) · [Fixed-peer load](peer.md)

## Where the allocation comes from

A reader holding the previous frame can force a replacement buffer. On
bytes 1.12.1 the replacement in this case had 65,536 bytes, below the
69,632-byte initial target. Once the owner was released, a later frame
crossed the end of that window. The [decoder](../../../../pbrs-grpc/src/h2_backend/codec/framed_read.rs)
asked to reclaim the full target, even though the frame itself fit.
The [test failed](red.txt) on a 68-byte DATA frame split after byte 52.

The trial makes a single reclaim attempt for the smaller of the frame
size and the staged target. It still reserves the staged target on
failure. The 72 combinations in the regression exercise both held and
released owners, six splits including incomplete lengths, and six sizes
up to the 1 MiB payload limit set by the test. All [14 reader tests and
1,116 library tests](checks.txt) passed on the trial.

Across six blocks the trial avoided growth in six of 14 cases. It
copied 3, 9 or 52 prefix bytes in those cases. With 52 bytes of a
68-byte frame, CPU per frame fell from 29.38 to 29.02 ns over the
whole cycle (5/6 pairs). Adjacent widths each split 3/6. The two-byte
split lost all six pairs despite unchanged growth and copy counts.
The 1 MiB control rose from 43.23 to 46.54 ns per frame. A held slice
still required growth, and both versions performed the same number of
reads in every case. There is no consistent CPU improvement.

The [probe](probe.rs) drives the real `FramedRead::poll_frame` with a
deterministic source. Each process first verifies the bytes of every
frame. It then repeats the cycle without the counters. The six blocks
reverse pair order and shuffle cases. CPU includes process startup,
validation and exit. Each measurement repeats 1,000 cycles, or one
million for a single cold frame. A growth flag means that after dropping
all frames the buffer could reclaim more than the observed window.
Visible spare capacity alone can hide a large retained prefix.

The scratch column counts bytes moving through the temporary input buffer
during rollover. The other two columns track only the target prefix.
A forced detach or a move back to the original base without growth counts
as a copy. Other moves are unclassified. Allocator-internal copies remain
unknown. Child high-water RSS can include the Python launcher. Use the
growth flags to assess this mechanism.

## Load with a fixed Tonic peer

**Keep the current reader.** The trial and Tonic each passed 44/48
windows and the original reader passed 39/48. Each arm received 156,000
scheduled offers. The original missed 99, the trial 20 and Tonic 61,
all before dispatch. Every started call completed successfully. These
totals combine different loads. See [all 24 rows](peer.md) before
interpreting them.

With a fixed Tonic client sending 54-byte messages in a pipeline, both
controls completed all offers. The trial missed 15. Its median window
p99 fell from 4.393 to 3.692 ms but it beat the original in only two
paired blocks. Tonic took 2.138 ms. With the server fixed, trial client
p99 fell on all three pipelined sizes by median, yet it still lost five
offers at 54 bytes. Ping-pong server p99 rose from 4.839 to 6.373 ms
(1/6 pairs faster). Client p99 rose from 10.486 to 11.165 ms (3/6).
The large difference between the two Tonic controls for identical
ping-pong traffic illustrates the host variation.

Each run starts a new server. The Tonic 0.14.6 peer always uses the
before binary. The varied endpoint is either native before, native
with the trial, or Tonic. All use Prost 0.14.4 with full request and
response validation against deterministic noise. [Protoc](sizes.py)
independently confirms the message sizes. A 54-byte message plus five
gRPC and nine HTTP/2 header bytes makes 68 bytes when carried in one
DATA frame. The load driver does not force a frame boundary or count
how often the decoder encounters this split.

Six blocks cover all endpoint orders. Each two-second run schedules
2,000 pipelined or 500 ping-pong calls/s, each with 32 exchanges, after
three warmups. One h2c connection allows 64 calls in flight. We use the
same 20 ms end-to-end p99 screen in all cells. It applies to the full
RPC including scheduling lag. A run with a missed offer also fails.
CPU covers the client process lifetime and the server from readiness
until the client exits, including warmups. Server CPU uses Linux clock
ticks. Denominators count 32 message pairs per successful measured RPC.
The raw reports omit histogram bins and individual sample vectors.

Linux x86-64, AMD EPYC 9V74, four CPUs of quota, shared host, December
20, 2026. Two workers per endpoint, CPUs 0–1 server and 2–3 client.
The decoder ran separately on CPU 2. Fixed binary layouts leave
[layout bias](https://people.cs.umass.edu/~emery/pubs/stabilizer-asplos13.pdf)
uncontrolled. These two-second windows cannot qualify small differences.
This is a gRPC test service comparison. The
[earlier SX study](https://github.com/mingley/pure-protobuf/blob/8067f36a69ddea9bea7777248f72b3d6190ba044/docs/evidence/sx-frame-growth/README.md)
used a different echo service and an earlier reclaim point. Independent
SX runs on both servers, TLS, wire accounting, transport allocation
counts, flow control and hostile-peer checks remain open.

## Replay

Use Rust 1.100 and protoc 35.1 from the repository root on an idle Linux
host. [Build](build.sh) exports 6e42f436, applies the test and the trial
in order, and adds the probe only to the test binaries. The measured
before RPC binary came from 353b28fc, differing from 6e42f436 only in
the task list. The regression adds test code only. All experimental
changes are outside production.

```sh
dir=docs/evidence/scheduling-20261219/rollover
out=/tmp/pbrs-rollover
export PBRS_BENCH_LOCK=/tmp/pbrs-bench.lock
python3 -B "$dir/sizes.py"
bash "$dir/build.sh" "$out"
"$out/before" released_rollover_window_fits_a_split_frame_without_growing
"$out/after" --test-threads=1
python3 -B "$dir/measure.py" "$out/before" "$out/after" "$out/results.csv" --cpu 2
python3 -B "$dir/frames.py" "$out/results.csv"
python3 -B "$dir/peer.py" "$out/before-peer" "$out/after-peer" "$out/peer"
python3 -B "$dir/peer_report.py" "$out/peer"
```

The before regression is expected to fail. To verify both tables from
the archived samples without rebuilding, run the following commands.

```sh
dir=docs/evidence/scheduling-20261219/rollover
python3 -B "$dir/frames.py" "$dir/results.csv" | diff -u "$dir/frames.md" -
python3 -B "$dir/peer_report.py" "$dir/peer.jsonl.gz" | diff -u "$dir/peer.md" -
```
