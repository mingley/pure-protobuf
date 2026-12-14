# What does it cost to forward a message with packed IDs?

If your application parses a frame once and sends it once, use
`sharefullforward16`. Timing the same prepared message in a loop
would give a very different answer. In this local **dev-loop** study
(PK-04ar) on `60582a2`, the forwarding case reached **about 1.19× Prost** on CPU time.
Repeated writes of a single prepared message reached **2.92–3.04×**.

From a checkout, compare all 40 operations in one table or inspect
one operation in detail. Replaying the captures needs only Python.

```sh
study=docs/evidence/packed-forwarding-20261214
python3 -B "$study/forward.py" stages
python3 -B "$study/forward.py" report sharefullfirst16
python3 -B "$study/forward.py" report --all
python3 -B "$study/forward.py" original recheck
python3 -B "$study/forward.py" recheck
```

## Which step trails Prost?

**The first write of the 73-byte message.** We parsed each message
before timing its first serialization. Both libraries returned identical
bytes. On shared input, pbrs made four allocation requests for
161 bytes and Prost made one for 73 bytes. With the ID list absent,
both made one request for 55 bytes. When sending an unmodified
message a second time, pbrs also needed just the output allocation.

These are ratios of Prost CPU time to pbrs CPU time on logical CPUs
4 and 2. Higher favors pbrs. Each pair uses the same populated fields.
The [ownership check](verify.sh) verifies which payloads share the input.

| Shared message | Without IDs | With 16 IDs | With 16 IDs and both payloads shared |
| --- | --- | --- | --- |
| Parse and drop | 0.977 / 0.956 | 1.121 / 1.144 | 1.139 / 1.142 |
| Parse and forward | 1.111 / 1.112 | 1.185 / 1.188 | 1.184 / 1.184 |
| First write of each message | 1.584 / 1.564 | 0.855 / 0.846 | 0.831 / 0.801 |
| Second write of each message | 1.921 / 1.859 | 2.539 / 2.501 | 2.514 / 2.595 |
| Repeated writes of one message | 2.054 / 2.082 | 2.915 / 3.035 | 2.972 / 3.027 |

The first write also trailed on borrowed input (0.670 / 0.800).
Here pbrs requested 161 bytes in four calls and Prost 97 in two.
On shared input, default pbrs first-write p50/p99 was 150/1,041 ns
and 141/1,051 ns. Prost in the same executable measured 170/231 ns
and 170/250 ns. For a full parse and forward, pbrs measured 470/621 ns
and 470/631 ns. Batch preparation and memory reuse differ between
those loops. The empty timer measured 20/40 ns on both CPUs.

Across this selected mix, **0/40 reached 3× on both clocks and CPUs
and 14 trailed Prost throughout**. On the base, 2/40 reached 3×
(both repeatedly wrote a single prepared message) and 13 trailed.
These results cover one host and one fixture family. No throughput,
reflection, C kernel or general speed claim follows.

## Did the parser change cause the slowdown?

[PK-04aq](../packed-byte-sibling-20261214/README.md#next-experiment)
reported a 3–4% CPU cost in `sharefullforward16`. We rebuilt that
consumer first, then added the separate timing loops. Each cell below
is old pbrs CPU time divided by new pbrs CPU time in ten additional
paired blocks per CPU. Below one means the newer code took longer.

| Shared forwarding control | First executable, CPUs 4 / 2 | Second executable, CPUs 4 / 2 |
| --- | --- | --- |
| Original consumer, 16 IDs | 0.964 / 0.970 | 0.968 / 0.966 |
| Expanded consumer, 16 IDs | 1.033 / 1.048 | 0.967 / 0.981 |
| Expanded consumer, IDs absent | 1.001 / 0.997 | 1.006 / 0.989 |
| Expanded consumer, 16 IDs and shared payload | 0.970 / 0.992 | 0.977 / 0.989 |

The original loss reproduced. **The direction changed between builds**
in the expanded consumer. The shared payload variant still lost on both
builds. The [old](old/sharefullforward16.svg) and [new](new/sharefullforward16.svg)
profiles place the 12-instruction saving in `append_varint_run`
(252 to 240 per call). Total instructions fell from 6,265 to 6,253.
Both made 12 requests for 1,428 bytes. No measured work count rose
by more than 1%. The timings do not isolate a consistent cause.
Keep the original consumer as a control for any proposed fix.

## Next experiment

The [first-write profile](new/sharefullfirst16.svg) is byte-identical
to the [base profile](old/sharefullfirst16.svg). In 1,000 writes,
`Packed<VarintI32>::packed_bytes` accounts for 1,279,147 of 2,246,177
instructions including callees. The [current writer](../../../src/packed.rs)
decodes the untouched run into a vector and encodes it again. That
explains a cost shared by both revisions.

Try reusing a validated, unchanged `int32` run when every value is a
single byte. Keep the current fallback for other inputs. A minimal
64-bit varint can still change when decoded as `int32` and written
back. Check negative values, truncation to 32 bits, overlong encodings,
invalid input, edits, split runs, clones and custom codecs. Compare
against official implementations and rerun conformance before shipping.
Keep the detached and cached controls. On a 1,025-byte shared message
with 16 IDs, parse reached 1.273 / 1.310, parse and first sum reached
0.940 / 0.916 and a cached sum reached 0.681 / 0.699. Measuring a
prepared first sum separately is still open.

## What ran inside the timer?

Start with `sharefullforward16` for a service receiving a shared frame
and returning an owned message body. Use `fullforward16` if you have
a borrowed slice. The `16` means IDs 1 through 16 in one packed run.
With `0` the field is absent. Both fixtures keep the same scalar,
strings, nested metadata, one tag, one map entry and three-byte payload.
These are generated protobuf operations. No gRPC requests ran.

| Replace `forward` with | Per timed operation | Outside the timer |
| --- | --- | --- |
| `parse` | Parse and drop one message | Input construction |
| `forward` | Parse, serialize, drop output and message | Input construction |
| `first` | Serialize the next message in a batch, drop output | Parse the batch, drop messages afterwards |
| `again` | Same walk after writing each message once | Parse the batch and do the first writes, drop messages afterwards |
| `hot` | Serialize one message repeatedly, drop each output | Parse and prime one message, drop it afterwards |

Both peers return a fresh `Vec<u8>` on every write. For pbrs the consumer
calls `serialize()`. For Prost it calls `encode_to_vec()`. The [prepared
writes](writes.rs.inc) walk separate parsed objects backed by the
same input. Each batch includes 2,048 distinct warmup messages, then
one fresh object per sample. An assertion checks exact exhaustion.
The first and second writes use equal batch sizes and the same walk.
Priming also touches memory. A difference between the two cannot by
itself identify a cache. Subtracting separate parse and forward medians
would mix different loops and object lifetimes.

`share` gives both decoders a clone of an already shared `Bytes`.
Without it both get `&[u8]`. The [payload check](extra.rs.inc) compares
the final three bytes with each getter and checks the address while
the input is still live. On shared input, default pbrs `Rpc32` copies
the payload and Prost uses `Bytes`. For `selectedshare` we select
`Config::bytes` in pbrs too. Both then slice the same payload from
their input. On borrowed input neither getter aliases the caller.
This checks just the payload. Strings, the map and the IDs still
use each library's own storage.

In every case the [consumer](../packed-byte-sibling-20261214/consumer.rs)
checks the ID sum, exact reserialization, the result of appending
99 and an unchanged clone. The batch test checks two writes without
requesting IDs on that message. The one-key map makes output
order unambiguous. The split control sends eight packed runs and checks
their serialization as a single run. These valid inputs do not qualify
malformed input handling or the full protobuf specification.

## Reproduce the comparison

Run from a checkout with history. Use an empty scratch directory, two
available logical CPUs, Linux, GNU sed, Rust 1.100.0, Python 3.12,
protoc 35.1 and Valgrind 3.24. Here we used logical CPUs 4 and 2 on
one AMD EPYC 9V74. The [Cargo profile](../../../tests/proof/codec_benchmark/Cargo.toml)
uses thin LTO and one codegen unit. Both builds start from
[5fbd98f](https://github.com/mingley/pure-protobuf/commit/5fbd98ff32b66c64c3a52660b8d5416ecbb9f835).
The new build substitutes `src/packed.rs` from
[60582a2](https://github.com/mingley/pure-protobuf/commit/60582a246dedfb2fcc6d9129f1c481bc9430059a).
The other source change in the build inputs is confined to unit tests.

```sh
set -eu
prior="$PWD/docs/evidence/packed-byte-sibling-20261214"
study="$PWD/docs/evidence/packed-forwarding-20261214"
out=$(mktemp -d)
(
    cd "$out"
    bash "$prior/build.sh" old
    (cd old && python3 -B "$study/forward.py" original collect --profile)
    bash "$prior/build.sh" new 60582a246dedfb2fcc6d9129f1c481bc9430059a
    (cd new && python3 -B "$study/forward.py" original collect --profile)
    python3 -B "$study/forward.py" original report --results . --work
    python3 -B "$study/forward.py" original collect --cpus 4 2
    python3 -B "$study/forward.py" original recheck --cpus 4 2
    python3 -B "$study/forward.py" original report --results . sharefullforward16

    bash "$study/build.sh"
    (cd phases/old && bash "$study/profile.sh")
    (cd phases/new && bash "$study/profile.sh")
    bash "$study/verify.sh"
    cd phases
    python3 -B "$study/forward.py" report --results . --work
    python3 -B "$study/forward.py" collect --cpus 4 2
    python3 -B "$study/forward.py" recheck --cpus 4 2
    python3 -B "$study/forward.py" report --results . sharefullfirst16
)
```

The [case list](forward.py) reuses the [paired harness](../packed-field-group-20261214/README.md#reproduce-the-measurements).
Each CPU has 16 randomized blocks with order reversed in pairs. The
second CPU runs four times as many operations per batch. Ratios are
medians of within-block ratios. Each comparison uses the faster
of the two Prost 0.14.4 controls in that block. The nearest-rank
elapsed percentiles include timer cost and use 1,024 individual samples
per CPU, separate from the batches.

The [work counts before](old/work.json.gz) and [after](new/work.json.gz)
use a separate allocation build and Callgrind on the timing build.
Requests include reallocations. Byte counts are requested sizes,
which differ from peak memory and retained input. Instruction counts
use the slope from 500 to 1,000 timed calls. The [first](paired.json.gz)
and [longer](long.json.gz) captures record binary hashes. The
[recheck](recheck.json.gz) repeats CPU and elapsed batches in ten blocks
per CPU with two independently linked consumers per revision.
The [original control](original/recheck.json.gz) uses the same protocol
before adding the new operations.
