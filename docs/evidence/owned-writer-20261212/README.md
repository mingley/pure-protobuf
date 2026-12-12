# Owning or reusing protobuf output in Rust

**Need to keep the bytes?** Use `message.serialize()?`. **Can the next
write overwrite them?** Keep a `Vec<u8>`, call `clear()` between
messages and use `message.encode(&mut buffer)?`. `encode` appends
without adding a length prefix. The [Serialize example](../../../src/message.rs)
uses the default-feature `Int64Value` and runs with
`cargo test --locked -p pbrs --doc message::Serialize`.

On [`de99bd4`](https://github.com/mingley/pure-protobuf/commit/de99bd401c0d6af46f7d71f831b7f50a18d74576)
the mixed-width edit took 10.45 ns of CPU with reused output, versus
11.82 ns for Prost. Returning a new vector took 22.91 ns versus 17.41 ns.
**No case reached 3×.** PK-32l rejected both [compiler experiments](#two-rejected-changes).
The production serializer is unchanged.

## Compare the same output ownership

The [standalone consumer](choices.rs) updates a generated `Id` with
one `int64` field. Both implementations use [the same schema](../../../proto/codec_cases.proto)
and the same 1,024 inputs. Each operation has its own comparison.

| Operation | pbrs | Prost 0.14.4 | Allocation per edit |
| --- | --- | --- | --- |
| `direct` | `serialize` | `encode_to_vec` | One exact-size vector |
| `sized` | `serialized_len`, allocate, `encode` | `encoded_len`, allocate, `encode` | One exact-size vector |
| `reuse` | Clear and `encode` | Clear and `encode` | None after reserving 11 bytes |

The input names give the encoded integer width excluding the one-byte tag.
`mix` cycles through widths one to ten. Both owned paths requested 6,644
bytes in 1,024 mixed edits. Reserving in the caller still allocates on
each call. Reuse only applies if the previous payload can be consumed
before the next edit.

Times are median process CPU ns per edit. Ir is the rounded instruction
count. The ratio is the median of paired Prost CPU divided by pbrs CPU.
Wins count pairs where pbrs used less CPU. The [raw data](choices.json)
also includes wall times, allocation counts and executable hashes.

| API | Width | pbrs ns | Prost ns | pbrs Ir | Prost Ir | Ratio | Wins |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| direct | one | 25.21 | 16.70 | 217 | 171 | 0.667× | 0/18 |
| direct | three | 22.30 | 17.30 | 266 | 193 | 0.777× | 0/18 |
| direct | ten | 22.15 | 17.23 | 269 | 258 | 0.788× | 0/18 |
| direct | mix | 22.91 | 17.41 | 261 | 217 | 0.762× | 0/18 |
| sized | one | 25.77 | 20.16 | 222 | 193 | 0.784× | 0/18 |
| sized | three | 20.84 | 20.59 | 271 | 215 | 0.976× | 4/18 |
| sized | ten | 21.74 | 19.51 | 274 | 280 | 0.898× | 1/18 |
| sized | mix | 22.44 | 20.57 | 266 | 239 | 0.918× | 2/18 |
| reuse | one | 9.67 | 8.04 | 94 | 60 | 0.855× | 0/18 |
| reuse | three | 10.69 | 10.60 | 143 | 82 | 0.994× | 6/18 |
| reuse | ten | 10.60 | 14.37 | 143 | 144 | 1.347× | 18/18 |
| reuse | mix | 10.45 | 11.82 | 137 | 106 | 1.127× | 18/18 |

These are local **dev-loop** measurements on one AMD EPYC 9V74 Linux VM
using Rust 1.100.0, thin LTO, one codegen unit, protoc 35.1 and Valgrind
3.24.0. The driver checks wire output and lengths before timing. Each
of three logical CPUs ran all six API orders with alternating peer order.
Each block included 64 warmups then 614,400 edits. A separate binary
checked allocations twice over 1,024 calls. Ir comes from the difference
between 2,048 and 1,024 Callgrind iterations divided by 1,024.
These timings do not measure RPC tails, reflection or the C/C++ kernel.

### Where the three-byte cost remains

In the [direct pbrs profile](pbrs-direct.svg) and [Prost profile](prost-direct.svg),
subtracting 100,000 from 200,000 iterations removes setup and validation.
`malloc` and `free` together used 103 instructions per edit on both sides.
The generated writers used 78 (`write_to`) and 50 (`encode_raw`),
respectively. That accounts for 28 of the 73 extra instructions. The
other 45 are outside the writers. Instruction counts alone cannot
explain the CPU difference.

| Direct profile | Total Ir | malloc Ir | free Ir | Writer Ir |
| --- | ---: | ---: | ---: | ---: |
| pbrs 100,000 | 28,180,957 | 3,841,490 | 6,771,016 | 7,884,864 |
| pbrs 200,000 | 54,780,957 | 7,641,490 | 13,271,016 | 15,684,864 |
| Prost 100,000 | 20,876,334 | 3,919,523 | 6,771,016 | 5,156,800 |
| Prost 200,000 | 40,176,356 | 7,719,523 | 13,271,016 | 10,156,800 |

## Two rejected changes

The [larger driver](../inline-writer-20261212/README.md) toggles one bit
at a fixed width. It has different inputs and surrounding code from the
standalone application. Keep comparisons within each driver.

[Baseline](base.svg) · [Prost](prost.svg) · [Borrowed vector](borrow.svg) · [Outer inline](outer.svg)

Each trial changed one line of the [owned serialization macro](../../../src/gen_support.rs)
in a private tree. Both preserved the size check. We required 2% fewer
instructions for an edited three-byte owned ID with no primary regression
above 1%. Each failed the [25-case screen](screen.py), so we stopped
before the full timing, allocation and compatibility gates.

| Build | Edited owned Ir, 3 bytes | Unchanged reused Ir, 1 byte | Unchanged reused Ir, 2 bytes | Driver text bytes |
| --- | ---: | ---: | ---: | ---: |
| [Current](before.json) | 259 | 51 | 58 | 480,620 |
| [Borrowed vector](borrow.json) | 240 | 52 | 59 | 484,200 |
| [Outer inline](outer.json) | 265 | 51 | 58 | 484,756 |

- [Borrowing the vector again](borrow.patch) gave the owned call a
  distinct writer instantiation. The binary also lost its separate
  `Id::write_to` symbol for reused vectors. The two short unchanged cases rose 1.96% and 1.74%.
- [Forcing only `serialize` inline](outer.patch) kept the separate
  writer. The driver now called a separate closure. All ten screened
  owned cases went over the regression limit.

## Next experiment

Stop tuning inline hints. Split the remaining 45 instructions outside
the writers into field update, size calculation, checks and return
handling using the same changing inputs in each implementation. Compare
both direct and sized output. Check whether the dominant cost survives
a second consumer before changing the runtime. Retain short reused
writes, [populated unknown fields](../unknown-encode-20261212/README.md)
and [protoc checks](../inline-writer-20261212/README.md#check-output-with-protoc).
See the [gap audit](../../gap-audit.md) for transport and kernel work.

## Replay

From the repository root with Python 3.10 or newer, replay the saved
observations without building Rust. The last two reports identify the
failed cases.

```bash
repo=$PWD
proof=$repo/docs/evidence/owned-writer-20261212
python3 -B "$proof/choices.py"
python3 -B "$proof/screen.py" borrow
python3 -B "$proof/screen.py" outer
```

For a fresh local comparison, use Linux with at least three available
CPUs and the paths above. The archived run reused the earlier baseline
binary after comparing every exported input. Binary hashes can change
with build paths. Keep the checkout unchanged with temporary Git indexes.

```bash
base=de99bd401c0d6af46f7d71f831b7f50a18d74576
scratch=$(mktemp -d)
build=$proof/../varint-writes-20261212/build.sh
(
  set -euo pipefail
  cd "$scratch"
  bash "$build" "$repo" base "$base"
  python3 -B "$proof/../unknown-encode-20261212/edits.py" before --run
  bash "$proof/choices.sh"
  python3 -B "$proof/choices.py" --run
  for peer in pbrs prost; do
    for count in 100000 200000; do
      trace="$peer-$count.flame"
      valgrind --quiet --tool=callgrind --separate-callers=12 --compress-strings=no \
        --compress-pos=no --callgrind-out-file="$trace" ./choices.cpu "$peer" direct three "$count"
      callgrind_annotate --auto=no --inclusive=yes --threshold=100 "$trace" > "$trace.txt"
    done
  done
  for name in borrow outer; do
    (
      export GIT_INDEX_FILE="$scratch/$name.index"
      git -C "$repo" read-tree "$base"
      git -C "$repo" apply --cached --unidiff-zero "$proof/$name.patch"
      git -C "$repo" write-tree > "$name.tree"
    )
    mkdir "$name"
    (cd "$name" && bash "$build" "$repo" candidate "$(cat "../$name.tree")")
    cp "$name/candidate.cpu" "$name.cpu"
    python3 -B "$proof/screen.py" "$name" --run
  done
  size base.cpu borrow.cpu outer.cpu
  for name in base prost borrow outer; do
    bin=$name
    peer=pbrs
    if [ "$name" = prost ]; then bin=base; peer=prost; fi
    valgrind --quiet --tool=callgrind --separate-callers=12 --compress-strings=no \
      --compress-pos=no --callgrind-out-file="$name.flame" "./$bin.cpu" "$peer" scalar 3 200000
  done
)
```
