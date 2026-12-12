# Serializing packed int64 after an edit

[Edit a repeated number](../../guides/codegen.md#edit-a-repeated-number-in-place) ·
[Reproduce](#reproduce) · [Next experiment](#where-the-time-goes)

Editing one of 64 mixed IDs and serializing the message now takes three
allocation requests, down from seven. Prost takes one. The longer local
comparison measured 264.70 ns of process CPU, down from 285.66 ns. Both
64 and 256 IDs improved in all 24 pairs on three CPUs.

If you need the same message bytes twice, save the first result of
`serialize()`. Reading the packed field preserves its cached bytes.
Requesting a mutable view invalidates them. Even with a cached field,
serializing the whole message still creates an output buffer.

## How it works

PK-32e · A13 and A15 · December 12, 2026. On
[`e96cb95`](https://github.com/mingley/pure-protobuf/commit/e96cb95dc6c18fc17f7f2ecee7ee2acec4f1447d),
the first serialization after an edit added one varint at a time and
grew the buffer when it ran out of space. The [previous trace](../packed-mutation-20261212/README.md#where-the-seven-requests-come-from)
identified five reallocations at 64 IDs and eight at 256. We tested
whether skipping early growth would reduce requests for both indexed
edits and whole-field replacements.

[`4372451`](https://github.com/mingley/pure-protobuf/commit/4372451d5201c85909952b6f254558403bd1acfe)
estimates how a fresh byte vector would grow over the first few values.
A single negative ID already needs ten bytes. Nine one-byte values
are enough to exceed the initial eight bytes. After that short prefix,
the estimate allows at least one byte for each remaining ID and skips
the intervening doublings. The regular varint encoder writes the bytes
and can grow the buffer further. Correctness is independent of how
`Vec` actually grows. Existing buffers and runs up to 16 values use
the original loop.

The [allocation sweep](sweep.json) checked seven distributions at every
length from 1 through 260. Both requests and requested bytes fell in
all 1,708 cases from 17 through 260. All 112 shorter cases were unchanged.
Requested bytes count each reallocation at its full new size. They do
not measure peak or retained memory.

## Results

Local dev-loop measurements of default generated Rust bindings. Each
triple gives **before / after / Prost 0.14.4**. CPU figures are medians
across all six peer orders. Ir is the difference between Callgrind
counts for 2,048 and 1,024 iterations divided by 1,024, rounded here.
The [before capture](before.json) and [three-way results](samples.json)
record binary hashes, CPU, wall time, allocation counters and instructions.

| Operation | IDs | CPU ns | Ir | Requests | Requested bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| emit | 1 | 47.84 / 48.42 / 23.17 | 679 / 678 / 250 | 2 / 2 / 1 | 11 / 11 / 3 |
| short | 9 | 62.06 / 62.24 / 39.43 | 919 / 915 / 621 | 3 / 3 / 1 | 35 / 35 / 11 |
| short | 16 | 65.80 / 65.18 / 63.08 | 1015 / 1011 / 940 | 3 / 3 / 1 | 42 / 42 / 18 |
| short | 17 | 92.78 / 75.97 / 67.05 | 1422 / 1149 / 981 | 4 / 2 / 1 | 75 / 51 / 19 |
| short | 64 | 152.58 / 112.69 / 229.04 | 2615 / 1812 / 3100 | 5 / 2 / 1 | 186 / 130 / 66 |
| double | 256 | 384.85 / 299.87 / 1040.99 | 7728 / 6293 / 15081 | 8 / 2 / 1 | 1531 / 1027 / 515 |
| negative | 256 | 2212.05 / 2198.67 / 1948.69 | 32379 / 30865 / 35038 | 10 / 5 / 1 | 7673 / 7363 / 2563 |
| nine | 64 | 629.33 / 609.13 / 446.37 | 9493 / 8677 / 8489 | 8 / 4 / 1 | 1722 / 1587 / 579 |
| edge | 64 | 174.66 / 125.55 / 241.27 | 3102 / 2064 / 3473 | 6 / 2 / 1 | 351 / 231 / 103 |
| emit | 64 | 285.03 / 265.74 / 269.38 | 5041 / 4289 / 5005 | 7 / 3 / 1 | 760 / 640 / 256 |
| emit | 129 | 482.70 / 448.71 / 528.32 | 8331 / 7315 / 9829 | 8 / 3 / 1 | 1527 / 1279 / 511 |
| emit | 256 | 901.21 / 875.49 / 1104.32 | 15753 / 14418 / 20755 | 10 / 4 / 1 | 5197 / 4693 / 1109 |
| emit | 1024 | 3352.90 / 3282.48 / 4558.18 | 56472 / 54170 / 85008 | 12 / 4 / 1 | 21069 / 19029 / 4693 |
| cached | 64 | 289.70 / 265.84 / 274.60 | 5134 / 4382 / 5096 | 7 / 3 / 1 | 760 / 640 / 256 |
| cached | 256 | 919.70 / 891.57 / 1129.82 | 15990 / 14655 / 20990 | 10 / 4 / 1 | 5197 / 4693 / 1109 |
| first | 64 | 673.41 / 604.04 / 546.97 | 10770 / 9428 / 9876 | 11 / 7 / 6 | 1904 / 1784 / 1248 |
| warm | 64 | 21.59 / 21.23 / 268.86 | 262 / 262 / 5001 | 1 / 1 / 1 | 256 / 256 / 256 |
| roundtrip | 64 | 454.21 / 387.33 / 344.22 | 7292 / 6100 / 6123 | 11 / 7 / 3 | 1440 / 1320 / 800 |
| short | 1024 | 1010.74 / 931.18 / 3587.29 | 16968 / 15397 / 46313 | 9 / 2 / 1 | 3067 / 2051 / 1027 |

- `emit` changes one ID before each serialization. `cached` replaces
  the entire field from a previously read message before serializing.
  Both start with a populated destination whose encoding was checked.
  `warm` serializes the same populated field without another write.
- `first` includes parsing, editing one ID and serializing. `roundtrip`
  parses a three-ID prefix, replaces it with the whole input and serializes.
  Each peer owns its message and returns fresh output bytes.
- The mixed input negates every third index. The other edit-and-encode
  shapes exercise one-byte (`short`), two-byte (`double`), nine-byte
  (`nine`), ten-byte (`negative`), and cycling one- through ten-byte values
  (`widths`). `edge` uses four negatives, one 128 and otherwise zeros at
  64 IDs. [Consumer code](encode.rs) · [Mixed edits](../packed-mutation-20261212/mutation.rs)

### Stability and limits

In the [longer alternating comparison](repeat.json), the CPU cost of one edit
followed by serialization fell from 285.66 to 264.70 ns at 64 mixed IDs
and from 901.39 to 872.18 ns at 256. Replacing the entire field before encoding improved
in 23 of 24 pairs at 64 and 22 of 24 at 256. At 64 one-byte IDs the
median fell from 155.24 to 112.93 ns. Reading cached output was flat
at 20.94 to 20.98 ns. One mixed ID rose from 49.09 to 49.51 ns.
At 256 negative values the median rose from 2,205.10 to 2,217.89 ns
even though 18 of 24 pairs improved.

A [three-CPU repeat with Prost](peers.json) ran all six peer orders on
each CPU. Each ratio divides Prost CPU time by the new pbrs CPU time
in the same block. Higher is better for pbrs.

| Edit and serialize | Minimum | Median | Maximum | Pairs at 3× |
| --- | ---: | ---: | ---: | ---: |
| 17 two-byte IDs | 0.711 | 0.749 | 0.840 | 0/18 |
| 64 two-byte IDs | 1.720 | 2.188 | 4.558 | 1/18 |
| 256 two-byte IDs | 2.656 | 3.456 | 3.953 | 17/18 |
| 1,024 one-byte IDs | 3.673 | 3.850 | 3.981 | 18/18 |
| 64 mixed IDs | 0.891 | 1.012 | 1.157 | 0/18 |
| 256 mixed IDs | 1.027 | 1.269 | 1.459 | 0/18 |
| 256 negative IDs | 0.738 | 0.877 | 0.903 | 0/18 |
| Parse then edit 64 mixed IDs | 0.781 | 0.895 | 0.924 | 0/18 |

The initial six orders at 256 two-byte IDs ranged from 3.442× to
3.516×. One longer pair fell below 3×. The 1,024 one-byte case missed
3× in the shorter comparison, where the minimum was 2.716×. Prost won
every longer pair with 256 negative IDs or with parsing before the edit.

These are short local comparisons of generated bindings. They do not
establish per-call tails, production or gRPC performance, the speed of
the Google-generated kernel, or 3× across the product matrix.

### Rejected estimates

- Measuring every varint exactly reduced the 64-ID mixed case to two
  requests but raised instructions by 30.21% for 256 one-byte IDs.
- Reserving one byte per ID plus nine more for each negative value
  missed the two-byte values. At 129 mixed IDs, requested bytes rose
  from 1,527 to 2,032 despite fewer requests.
- Writing a prefix into the vector before reserving left five requests
  at 64 mixed IDs. At 256 IDs, replacement plus serialization rose from
  923.18 to 933.33 ns in a longer check.
- Starting the estimate at nine IDs cost 12.63% more instructions for
  nine one-byte values. The median rose from 63.95 to 71.72 ns, losing
  23 of 24 pairs. Keeping runs through 16 on the original loop brought
  the nine-ID result back to 63.80 versus 64.15 ns in the final
  repeat. At 17 values the new path won all 24 pairs, 85.27 versus 75.93 ns.

## Where the time goes

In a profile of 5,000 edits and serializations at 64 mixed IDs, the
packed encoder used 21,344,760 of 24,772,549 instructions under `main`
[before](base.svg) and 18,331,680 of 21,758,746 [after](candidate.svg).
These inclusive counts include setup and warmups. The timing executable’s
text grew by 304 bytes. The [allocation trace](../packed-mutation-20261212/allocations.py)
matched the instrumented counts for edits and replacements. Each now
allocates one packed buffer, grows it once at 64 IDs or twice at 256,
and allocates one final message.

At 256 negative IDs, `encode_varint_slow` and its callees used 25,510
of 30,865 instructions per operation. The portion attributed directly
to [`src/wire.rs`](../../../src/wire.rs) stayed at 18,432 instructions
before and after this change, or 72 per negative ID. Nine-byte positive
IDs used 70 each. The one- and two-byte controls never called this loop.

**Next experiment.** Test whether emitting a known ten-byte value
without the general loop helps. Check nine-byte positive values and
one- and two-byte controls separately. Keep the small scalar encoder,
cached reads, code size and the allocation sweep as controls.

## Correctness and rollback

The [public allocation test](../../../tests/repeated_storage.rs)
observed four requests from both paths before the fix. It now checks
for fewer requests than the one-at-a-time reference and zero new
requests on the cached read. The [wire test](../../../src/packed/wire_tests.rs)
compares the output with individual varints for empty, reserved and
prefilled buffers, moving the first wide value through ten positions.

On the runtime commit, Google’s v35.1 [conformance runner](conformance.json)
passed all 5,631 binary and JSON plus 909 text cases on each of two
required passes and one recommended pass with no skips. This covers
the native test program through Edition 2023. The [separate Google
test program](../../gap-audit.md) has its own coverage gaps. The
shared Rust suites passed 248 tests with seven documented exclusions.

The [comparison](check.py) requires at least 2% fewer allocation requests
on mixed `emit` and `cached` at both 64 and 256 IDs. All four passed.
No case among 72 exceeded the 1% regression limit for instructions,
allocation count or requested bytes. Revert if a replay misses a target,
fails the control limits or breaks wire or cache correctness.

## Reproduce

Replay the committed data with Python 3.10 or later.

```sh
proof=$PWD/docs/evidence/packed-output-20261212
python3 -B "$proof/check.py" before
python3 -B "$proof/check.py" samples
python3 -B "$proof/sweep.py"
python3 -B "$proof/repeat.py"
python3 -B "$proof/peers.py"
```

For new measurements use Linux with at least three allowed CPUs and
both commits in the checkout. This run used an AMD EPYC 9V74 VM,
rustc 1.100.0, protoc 35.1, Valgrind 3.24.0 and Python 3.12.14.
The [build script](build.sh) compiles the same [schema](../../../proto/codec_cases.proto)
and [locked consumer](../../../tests/proof/codec_benchmark/Cargo.toml)
twice per revision. Only the separate allocation build counts requests.
The timed builds run 64 warmups per process. The main comparison used
CPU 4, 100,000 iterations per timing, and 50,000 for string copies and
round trips. Each peer ran an odd number of edits in the build smoke
checks to verify the final value. Rebuilding the two revisions in the
same paths reproduced all four hashes. Debug information can embed paths.

```bash
repo=$PWD
proof=$repo/docs/evidence/packed-output-20261212
scratch=$(mktemp -d)
(
  set -eu
  cd "$scratch"
  bash "$proof/build.sh" "$repo" base
  python3 -B "$proof/check.py" before --run
  bash "$proof/build.sh" "$repo" candidate
  python3 -B "$proof/sweep.py" --run
  python3 -B "$proof/repeat.py" --run
  python3 -B "$proof/check.py" samples --run
  python3 -B "$proof/peers.py" --run
  python3 -B "$proof/../packed-mutation-20261212/allocations.py"
  for name in base candidate; do
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="$name.flame" \
      "./$name.cpu" pbrs emit 64 5000
    callgrind_annotate --inclusive=yes "$name.flame" > "$name.txt"
  done
)
```

To reproduce the negative-ID profile, run the following in `$scratch`.
Subtract the first count from the second and divide by 1,024. The
annotation gives instructions attributed to the source file. The call
edge in the trace includes callees.

```bash
for n in 1024 2048; do
  trace="candidate.negative.256.$n.out"
  callgrind_annotate --auto=no --inclusive=no --threshold=100 "$trace" |
    grep 'src/wire.rs:pbrs::wire::encode_varint_slow'
  grep -A2 '^cfn=pbrs::wire::encode_varint_slow' "$trace"
done
```

Run these checks from the root. For conformance we reused the pinned
runner and ran the same three passes as [the repository script](../../../scripts/conformance.sh).

```bash
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test google_shared --test upb_kernel
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo clippy --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel -- -D warnings
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
bash scripts/test-rust-out-shared.sh --offline
bash scripts/conformance.sh
```
