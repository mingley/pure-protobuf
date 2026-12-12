# Does moving a packed field avoid an allocation?

**PK-14i · local experiment · December 12, 2026** on
[`fb300fb`](https://github.com/mingley/pure-protobuf/commit/fb300fb2a582167ddfd66f4ef237d650d0ec3474).
Moving an owned `Vec<u32>` saved one allocation compared with copying a
borrowed slice in this caller. The [inline conversion trial](conversion.patch)
saved one more allocation on Rust 1.85 and **none** on Rust 1.100.
It also slowed a common refill case on 1.100. Keep the existing runtime.

For application code, see [when to move, copy or refill](../../benchmarks.md#replace-or-refill-a-packed-field).
A [test at `62a6147`](https://github.com/mingley/pure-protobuf/commit/62a614776fd108964d4119c13957cc9b9fdd5f0c)
moves 31 values with room for 32 into a populated message. After encoding,
the next push made no allocation. The test checks the encoded length and
exact bytes as the payload grows from 124 to 128 bytes. In a local control,
shrinking the input to fit before the move made the push allocate once.

## Replace and encode on Rust 1.100

The [generated callers](../packed-replace-20261212/replace.rs) replace a
populated `TestAllTypesProto3.packed_fixed32` and encode into reusable
storage. Compare across libraries within each row. Both peers receive the
same ownership and must produce the same independently constructed bytes.

| Operation | Words | CPU ns, pbrs / Prost 0.14.4 | Prost time ÷ pbrs time, CPU / wall | Allocation calls, pbrs / trial / Prost |
| --- | ---: | ---: | ---: | ---: |
| Copy slice | 16 | 122.27 / 141.11 | 1.155 / 1.158 | 4 / 4 / 1 |
| Copy slice | 256 | 168.65 / 325.63 | 1.933 / 1.953 | 4 / 4 / 1 |
| Move vector | 16 | 118.64 / 138.05 | 1.168 / 1.175 | 3 / 3 / 0 |
| Move vector | 256 | 155.94 / 324.58 | 2.085 / 2.107 | 3 / 3 / 0 |
| Clear and refill | 16 | 87.62 / 134.13 | 1.519 / 1.536 | 1 / 1 / 0 |
| Clear and refill | 256 | 127.49 / 310.32 | 2.497 / 2.534 | 1 / 1 / 0 |

None of these six cases reached 3×. [Times](replace.json) are medians of
12 process averages. Ratios are medians of paired ratios. Each process
times 2,400 batches of 64 after warm-up. The timer includes disposal of
the old contents and excludes preparing input, clearing output buffers
and verifying bytes. [Allocation counts](calls.json) use Callgrind on the
timing executables. [Subtracting 8 batches from 16](../packed-replace-20261212/calls.py)
cancels setup. A move also excludes one allocation for each prepared input.
Refill keeps capacity after a spike, as in the [shrink test](../packed-replace-20261212/README.md#after-a-large-batch).

## Why the trial stayed out

The [generated setter](../../../src/codegen/messages.rs) collects a
`Repeated` that boxes a vector, then `Packed::from_repeated` takes the
vector back out. We inlined just that conversion, keeping cell initialization
unchanged. On Rust 1.100, both copy and move still called `malloc(24)` from
[`Repeated::from_vec`](../../../src/repeated.rs). In the trial, the caller
read the vector back, freed the box and called `Packed::from_vec`. See the
[disassembly command](../packed-replace-20261212/README.md#where-did-the-extra-allocation-come-from)
using just `base.replace.cpu` and `trial.replace.cpu`.

- The [baseline](baseline.json) and [20 range and parse controls](controls.json)
  cover owned and reused outputs. The 16-word range setter and first
  write to reused output took 2,196 instructions in both builds.
  Compare [before](base.svg) and [after](trial.svg) for this caller.
- On [Rust 1.85.0](calls-msrv.json) the same trial removed both 24-byte
  sites. Copy went from four calls to three, move from three to two and
  refill stayed at one for both sizes. The [20 instruction controls](controls-msrv.json)
  changed by less than 0.06%. We measured timings on Rust 1.100 only.
- The 16-word refill took 87.62 vs 98.12 median CPU ns in base and trial.
  The trial lost all 12 pairs. [28 other writes](paired.json) stayed
  within 1% on instructions and 2% on CPU and elapsed time. In the
  [longer run](long.json), editing a message with earlier fields and
  returning a new buffer crossed 2% on both clocks, losing 12/16 CPU pairs.
- [Large inputs](large.csv.gz) exceeded 2% extra CPU in 5/40 default
  and 3/20 [heap controls](../packed-fixed-20261212/README.md#why-check-the-allocator).
  Allocation counts and bytes matched between the two pbrs builds.
  This shared host cannot isolate the cause of the timing differences.

## Next experiment

Try collecting straight into `Packed<C>` through `FromIterator<C::Elem>`
in an isolated generator and runtime pair. Keep the existing constructor for
older generated code. Check the [runtime matrix](../packed-fallback-20261212/README.md#runtime-versions)
before changing emission. Older runtimes lack the trait implementation.
Preserve empty input, interrupted collection, spare capacity, renamed
dependencies and alloc-only builds. Require one fewer call for copy and
move in the timing executable and repeat the instruction and timing checks.

## Replay

From the repository root, check the saved samples with Python 3.12
or run the public API tests.

```sh
d=docs/evidence/packed-conversion-20261212
bash "$d/replay.sh"
cargo test --locked -p pbrs --test repeated_storage --test runtime packed_setter
```

For fresh measurements use the [Linux prerequisites](../packed-empty-20261212/README.md#replay),
including [Google's v35.1 build](../../../scripts/conformance.sh).
Each command exports the pinned revision to a new directory and applies
the trial there. Run them separately on an idle host.

```sh
bash "$d/replay.sh" "$(mktemp -d)/stable"
bash "$d/replay.sh" "$(mktemp -d)/minimum" --msrv
```

The local screen used Linux x86-64, AMD EPYC 9V74, glibc 2.41, Valgrind
3.24 and Rust 1.100.0 with release thin LTO and one codegen unit. Both
builds passed Google's required suite twice and recommended once through
Edition 2023, with 5,631 binary and JSON cases and 909 text cases per
run. The public test passed on Rust 1.85.0 and 1.100.0. Request
tails, Arm, reflection, direct C kernels and gRPC need independent evidence.
