# Can a packed numeric field skip its first copy?

**PK-14c, dev-loop, December 12, 2026. Both patches held.** On a new
5 MB batch of `fixed32` values, writing to a reusable vector avoided one
5 MB allocation and took about one eighth the CPU time. The same patches
added **4.29%** to the instruction count for a repeated write of a
16-value parsed message. Tests and a [guide to preserving float bits](../../guides/codegen.md#compare-packed-floats-by-their-bits)
landed at [`bf2ce14`](https://github.com/mingley/pure-protobuf/commit/bf2ce149f60fcc9266a364580544131f5ccdccea).
The runtime still caches the packed copy.

## What to try next

Start with `parsed repeat reuse 16` in the [small controls](controls.py).
A Callgrind comparison gave 321 exclusive instructions per iteration
in the generated `TestAllTypesProto3` writer before the change. Both
trials used 302 there and 46 in separate fixed-width `packed_bytes`
calls, a net increase of 27. The baseline had zero separately attributed
instructions in those calls. Identical functions can share a symbol.
A label such as `Ieee32` does not identify the field that was populated.

Test whether inlining just the empty-field check before dispatch avoids
calls for absent fixed-width fields. Count calls and instructions on
empty, one-field and mixed messages. Check generated code size and
throughput with small payloads before repeating the large runs. Leave
`PackedCodec` unchanged until the maintainer approves an extension or a
private alternative is demonstrated. Require Miri, a safety review of
the longer-lived byte view and a big-endian check before shipping.

## Why the size of the batch matters

Both trials start at [`ccee1f6`](https://github.com/mingley/pure-protobuf/commit/ccee1f64b65e79520d9638e7992e0480b8a0a5b3)
and preserve the parsed wire path. [Borrow](borrow.patch) asks the codec
for a view of its values after checking the lazy decoded cache.
[Direct](direct.patch) asks earlier, when a nonempty field has values
and no wire bytes. Neither requires a cast of generic user data.
Only the six built-in fixed-width numeric codecs reuse their existing
little-endian slice conversion. Other codecs get the default `None`
and keep their encoder. A safe custom codec can have a unique wire
representation different from its memory layout, as the
[custom codec test](../../../tests/runtime.rs) demonstrates.

The table shows median process CPU in microseconds per write.
Ratios are medians of paired times. Larger ratios favor the trial.
All rows below use a 5,000,000-byte payload plus six bytes of framing
and the default allocator. Each patch had its own base and Prost runs.

| Patch | Operation | Base | Trial | Prost | Base / trial | Prost / trial |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Borrow | Build and write, owned | 3,074.9 | 1,856.6 | 2,391.8 | 1.68× | 1.29× |
| Borrow | Build and write, reused | 2,132.4 | 347.7 | 986.7 | 6.23× | 2.87× |
| Borrow | First after setter, reused | 1,297.1 | 154.9 | 834.5 | 8.40× | 5.30× |
| Direct | Build and write, owned | 2,949.4 | 1,854.3 | 2,357.0 | 1.61× | 1.29× |
| Direct | Build and write, reused | 2,107.1 | 342.4 | 983.7 | 6.25× | 2.93× |
| Direct | First after setter, reused | 1,323.8 | 156.7 | 810.7 | 8.48× | 5.18× |

Both trials removed exactly one payload-sized allocation in all 16
construction and first-after-setter cases and all eight corresponding
[glibc controls](../packed-fixed-20261212/README.md#why-check-the-allocator).
For the 5 MB first write into reused output, changing glibc settings
reduced the base-to-trial ratios to 1.87× and 2.06×. Keep that
sensitivity visible. With defaults, 20/40 Borrow and 22/40 Direct
cases reached 3× Prost on both CPU and elapsed time in all eight pairs.
Neither satisfies the per-case goal.

In 16 longer default-allocator pairs, both trials beat the base in
all 16 first writes into reused 5 MB output. Median CPU ratios were
8.242× and 8.203×. The other seven selected large controls ranged
from 0.992× to 1.026× across both trials.

## Why the patches stayed out

Both exceeded the [1% instruction limit](../../scoreboard.md#win-rules)
on 10 of 20 short cases. For 16 values in reused output, whole-loop
instructions per iteration were as follows.

| Operation | Base | Borrow | Direct | Prost in Direct comparison |
| --- | ---: | ---: | ---: | ---: |
| Build and write | 2,362 | 2,066 | 2,066 | 3,825 |
| Repeat built | 619 | 643 | 643 | 2,153 |
| Repeat parsed | 629 | 656 | 656 | 2,153 |

Callgrind 3.24.0 counts come from subtracting 100 writes from 200 and
dividing by 100. They include clocks, setup inside the loop, checks
and destruction. They cannot be read as timing or isolated encoder
cost. The 1 MB first-write flamegraphs show program work under `main`,
including the warmup and input preparation, for the [base](base.svg),
[Borrow](trial.svg) and [Direct](direct.svg).

## Replay and verify

Inspect the raw totals without compiling. The two programs validate
case ordering and print the per-case comparisons.

```sh
d=docs/evidence/packed-direct-20261212
python3 -B "$d/measure.py" "$d/paired.csv.gz"
python3 -B "$d/controls.py" "$d/controls.json"
python3 -B "$d/measure.py" "$d/direct.csv.gz"
python3 -B "$d/controls.py" "$d/direct.json"
```

Rebuild from the repository root on Linux with glibc, Bash, GNU patch,
Valgrind and the [PK-14b prerequisites](../packed-fixed-20261212/README.md#reproduce).
Use a new directory per patch. The [script](replay.sh) only patches a
temporary export. Set `CONFORMANCE_RUNNER` to the absolute path of the
v35.1 Google runner to include the three conformance passes.

```sh
bash docs/evidence/packed-direct-20261212/replay.sh /tmp/fixed-borrow borrow
bash docs/evidence/packed-direct-20261212/replay.sh /tmp/fixed-direct direct
```

The [paired driver](measure.py) uses the same generated Rust consumer,
Prost 0.14.4, schema, validation, workload sizes and compiler settings
as [PK-14b](../packed-fixed-20261212/README.md#what-counts-as-a-write).
The host was a shared AMD EPYC 9V74, x86-64 Linux, glibc 2.41,
rustc 1.100.0, thin LTO and one codegen unit. Every output must match
the fixture exactly. The default run covers 1 and 5 MB and 1 and 5 MiB.
The glibc sensitivity run uses decimal sizes. Each round alternates
Prost placement and balances the two runtime builds. Separate builds
count allocations. Longer controls compare the runtimes over 160 MiB
per process rounded down to full messages.

All three binaries passed two required passes and recommended
enforcement through Edition 2023, each with 5,631 binary/JSON and 909
text successes. The [reports](conformance.json) identify the patches,
runner and binaries. Both trial consumers passed the 51 runtime tests
from `bf2ce14` and the four-value `protoc` 35.1 control. Edits were
checked for correctness only. Big-endian execution, Miri, controlled
host latency tails, other payload types and direct upb C and C++
comparisons remain open. No transport performance was measured.
