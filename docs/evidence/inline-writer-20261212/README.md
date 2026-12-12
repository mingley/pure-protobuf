# Should a generated integer writer be inlined?

[Check output with protoc](#check-output-with-protoc) · [Compare with Prost](#compare-with-prost) ·
[Standalone results](#standalone-results) · [Next experiment](#next-experiment) · [Replay](#replay)

**Keep the current generator.** An edited three-byte ID returned in a
fresh vector took 23.34 ns of CPU on [`703fb91`](https://github.com/mingley/pure-protobuf/commit/703fb9115c1299bda0872e8deae7a6c271dd93cd),
22.84 ns with forced inlining and 11.42 ns with Prost. The trial saved
18 instructions but increased work for short unchanged messages and
lost 37/48 three-byte pairs in a second application. A regular inline
hint failed the same instruction checks. Neither change shipped.

## Check output with protoc

From the repository root with Rust and `protoc` on your path, run the
small check against your checkout. It builds the plugin and library,
generates messages in a temporary directory and runs a Rust consumer.
It needs no benchmark build or Valgrind.

```bash
bash docs/evidence/inline-writer-20261212/apps.sh
```

The [consumer](check.rs) compares implicit and optional `int64` fields
against `protoc --encode` for 0, 127, 128, 16384 and −1. Setting an
implicit field to zero omits it. An optional zero stays present until
cleared. It checks `serialized_len`, `serialize` and `encode` into an
exact slice with sentinel bytes, parses the results, forwards repeated
unknown tags and a group, and rejects two malformed groups. It also
regenerates Google's `Int64Value`. The [forwarding example](../unknown-encode-20261212/README.md#keep-new-fields-when-forwarding-an-older-message)
shows how to retain unknown fields when editing a message.

## What changed in the trial

PK-32k tested [forced](forced.patch) and [regular](hint.patch) hints on
`write_to` for a message with one non-repeated `int64`. Each patch
changed only the [generator](../../../src/codegen/parse.rs) in a
private Git tree. Both CLI plugins and the [Cargo build path](generator.rs)
emitted the same code as the baseline except for one attribute per
eligible writer. The [controls](controls.proto) include repeated,
two-field and string messages that must stay unchanged. The standalone
consumers use one shared, unchanged runtime.

| Bytes | Current | Forced | Regular |
| --- | ---: | ---: | ---: |
| Generated standalone Id | 13,717 | 13,739 | 13,731 |
| Generated codec cases from the Cargo build | 203,649 | 203,671 | 203,663 |
| `serialize` machine code | 367 | 703 | 703 |
| Separate `Id::write_to` for Vec | 358 | absent | absent |
| CPU executable text as reported by `size` | 480,620 | 480,460 | 480,492 |
| CPU executable on disk with debug info | 3,368,400 | 3,368,736 | 3,368,792 |

[Current profile](base.svg) · [Forced](candidate.svg) · [Regular](hint.svg) · [Prost](prost.svg)

Callgrind tracked an edited three-byte ID for 200,000 operations plus
64 warmups. Inclusive `serialize` fell from 172 instructions to 154.
The separate 78-instruction writer disappeared, while encoding the
integer still used 43 instructions. Allocation and release used 38 and
65 instructions respectively across the peers. Both libraries requested
one allocation of four bytes per operation.

The [94-case check](samples.json) requires at least 2% fewer instructions
on the edited three-byte owned case with no primary regression over 1%
in instructions or allocations. Counts below are the difference between
2,048 and 1,024 iterations divided by 1,024, rounded. Forced inlining
raised the first two reused-buffer counts by 1.96% and 1.72%. No
allocation totals changed across the 94 cases or [1,820 neighboring lengths](sweep.json).
The [weaker hint](hint.json) stopped after the 30-case instruction
screen. Only the forced variant received full timings and allocation checks.

| Operation | Width | Current | Forced | Regular | Prost |
| --- | ---: | ---: | ---: | ---: | ---: |
| Update, return new vector | 3 | 259 | 241 | 241 | 188 |
| Update, reuse vector | 3 | 119 | 117 | 117 | 93 |
| Unchanged, reuse vector | 1 | 51 | 52 | 52 | 42 |
| Unchanged, reuse vector | 2 | 58 | 59 | 59 | 55 |

## Compare with Prost

These are local development measurements on one Linux x86-64 AMD EPYC
9V74 VM with Rust 1.100.0, protoc 35.1, Valgrind 3.24.0 and Python
3.12. The [driver](../../../tests/proof/codec_benchmark/) uses the
[same schema](../../../proto/codec_cases.proto), Prost 0.14.4, thin LTO
and one codegen unit. Each peer checks output outside the timed loop.
Prost runs from the baseline binary. Both peers use the same ownership
for each comparison. `scalar` edits an ID and returns a new vector.
`setbuffer` edits it and writes into a cleared vector. `setsize` edits it
and asks for its encoded length.

**Before** is the current source at `703fb91`. **After** is the forced
trial. Times are median process CPU ns per operation over all six peer
orders on three logical CPUs after 64 warmups. Ratios use paired results.
Wins count pairs beating current pbrs. The last column counts pairs
using at most one third of Prost's CPU. No edited ID case met that goal.
The [raw data](orders.json) includes wall time. These measurements
do not establish production tails, kernel or RPC performance.

The [mixed driver](../scalar-encode-20261212/mixed.rs) cycles through
8,192 values. Short covers one to three bytes, wide eight to ten and
all one to ten. Owned writes improved for short inputs but lost 16/18
pairs for wide ones. [Changing-width data](mixed.json)

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setsize | short | 1.96 | 2.06 | 1.12 | 0.959× | 2/18 | 0.538× | 0/18 |
| setsize | wide | 1.94 | 1.67 | 1.11 | 1.167× | 18/18 | 0.665× | 0/18 |
| setsize | all | 1.93 | 1.76 | 1.11 | 1.093× | 16/18 | 0.637× | 0/18 |
| setbuffer | short | 10.24 | 9.50 | 9.62 | 1.108× | 16/18 | 1.017× | 0/18 |
| setbuffer | wide | 10.96 | 9.47 | 14.12 | 1.148× | 17/18 | 1.490× | 0/18 |
| setbuffer | all | 10.82 | 9.74 | 11.88 | 1.102× | 18/18 | 1.217× | 0/18 |
| scalar | short | 24.47 | 21.48 | 17.23 | 1.126× | 18/18 | 0.801× | 0/18 |
| scalar | wide | 22.06 | 22.85 | 17.08 | 0.966× | 2/18 | 0.745× | 0/18 |
| scalar | all | 22.63 | 22.76 | 17.21 | 1.008× | 10/18 | 0.765× | 0/18 |

<details>
<summary>All 62 fixed cases, including unchanged messages and controls</summary>

`buffer` and `owned` encode an unchanged ID. `batch` edits the first
of 256 packed IDs. The [control definitions](../unknown-encode-20261212/README.md#controls)
cover the surrounding operations. In particular, `warm` measures a
cached repeat, separate from the first encode.

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setbuffer | 1 | 8.56 | 10.27 | 4.87 | 0.862× | 5/18 | 0.485× | 0/18 |
| setbuffer | 2 | 8.83 | 8.92 | 5.19 | 0.976× | 3/18 | 0.583× | 0/18 |
| setbuffer | 3 | 9.71 | 9.44 | 5.50 | 1.007× | 12/18 | 0.583× | 0/18 |
| setbuffer | 4 | 11.18 | 10.50 | 5.63 | 1.058× | 17/18 | 0.546× | 0/18 |
| setbuffer | 5 | 9.80 | 9.67 | 6.28 | 1.029× | 14/18 | 0.655× | 0/18 |
| setbuffer | 6 | 9.75 | 9.54 | 6.63 | 1.033× | 12/18 | 0.699× | 0/18 |
| setbuffer | 7 | 10.03 | 9.70 | 7.21 | 1.028× | 14/18 | 0.745× | 0/18 |
| setbuffer | 8 | 11.18 | 10.77 | 7.92 | 1.040× | 16/18 | 0.720× | 0/18 |
| setbuffer | 9 | 9.75 | 9.68 | 8.04 | 1.022× | 14/18 | 0.844× | 0/18 |
| setbuffer | 10 | 9.57 | 9.72 | 8.56 | 0.995× | 8/18 | 0.884× | 0/18 |
| scalar | 1 | 24.43 | 21.47 | 10.30 | 1.138× | 18/18 | 0.485× | 0/18 |
| scalar | 2 | 23.65 | 20.93 | 10.87 | 1.143× | 18/18 | 0.528× | 0/18 |
| scalar | 3 | 23.34 | 22.84 | 11.42 | 1.009× | 14/18 | 0.509× | 0/18 |
| scalar | 4 | 23.18 | 22.43 | 12.02 | 1.021× | 11/18 | 0.540× | 0/18 |
| scalar | 5 | 23.14 | 22.95 | 12.57 | 1.019× | 14/18 | 0.568× | 0/18 |
| scalar | 6 | 22.94 | 22.72 | 11.59 | 0.983× | 7/18 | 0.513× | 0/18 |
| scalar | 7 | 22.52 | 22.73 | 11.92 | 0.995× | 8/18 | 0.531× | 0/18 |
| scalar | 8 | 23.42 | 21.87 | 15.14 | 1.053× | 16/18 | 0.694× | 0/18 |
| scalar | 9 | 23.18 | 22.45 | 15.74 | 1.045× | 15/18 | 0.699× | 0/18 |
| scalar | 10 | 22.55 | 22.04 | 16.20 | 1.018× | 13/18 | 0.733× | 0/18 |
| batch | 1 | 277.1 | 277.7 | 908.4 | 1.001× | 9/18 | 3.284× | 17/18 |
| batch | 2 | 303.2 | 305.0 | 1,049.0 | 0.997× | 8/18 | 3.448× | 18/18 |
| batch | 3 | 951.0 | 949.2 | 1,141.9 | 1.001× | 10/18 | 1.188× | 0/18 |
| batch | 4 | 951.4 | 1,025.8 | 1,057.5 | 0.929× | 0/18 | 1.032× | 0/18 |
| batch | 5 | 1,064.1 | 1,210.6 | 1,212.2 | 0.885× | 0/18 | 1.010× | 0/18 |
| batch | 6 | 1,144.2 | 1,269.3 | 1,359.5 | 0.892× | 1/18 | 1.064× | 0/18 |
| batch | 7 | 1,207.5 | 1,277.7 | 1,509.4 | 0.947× | 1/18 | 1.176× | 0/18 |
| batch | 8 | 913.5 | 914.6 | 1,634.2 | 1.001× | 10/18 | 1.783× | 0/18 |
| batch | 9 | 916.4 | 915.2 | 1,772.3 | 1.002× | 10/18 | 1.941× | 0/18 |
| batch | 10 | 933.6 | 925.3 | 1,913.0 | 1.005× | 10/18 | 2.070× | 0/18 |
| setsize | 1 | 1.65 | 1.66 | 1.12 | 0.988× | 5/18 | 0.689× | 0/18 |
| setsize | 2 | 1.33 | 1.65 | 1.11 | 0.998× | 8/18 | 0.678× | 0/18 |
| setsize | 3 | 1.67 | 1.24 | 1.11 | 1.181× | 13/18 | 0.931× | 0/18 |
| setsize | 4 | 1.24 | 1.49 | 1.11 | 0.996× | 9/18 | 0.771× | 0/18 |
| setsize | 5 | 1.21 | 1.26 | 1.11 | 1.018× | 11/18 | 0.908× | 0/18 |
| setsize | 6 | 1.22 | 1.23 | 1.12 | 0.994× | 9/18 | 0.914× | 0/18 |
| setsize | 7 | 1.66 | 1.45 | 1.12 | 1.041× | 11/18 | 0.795× | 0/18 |
| setsize | 8 | 1.24 | 1.66 | 1.11 | 1.004× | 11/18 | 0.678× | 0/18 |
| setsize | 9 | 1.56 | 1.65 | 1.11 | 1.015× | 11/18 | 0.685× | 0/18 |
| setsize | 10 | 1.24 | 1.23 | 1.11 | 1.015× | 12/18 | 0.914× | 0/18 |
| buffer | 1 | 7.87 | 7.92 | 3.90 | 1.006× | 11/18 | 0.498× | 0/18 |
| buffer | 2 | 7.91 | 7.99 | 4.45 | 0.996× | 7/18 | 0.560× | 0/18 |
| buffer | 3 | 8.57 | 8.68 | 5.02 | 0.995× | 8/18 | 0.580× | 0/18 |
| buffer | 4 | 8.55 | 8.37 | 4.41 | 1.020× | 13/18 | 0.523× | 0/18 |
| buffer | 7 | 9.09 | 9.14 | 5.84 | 0.996× | 6/18 | 0.643× | 0/18 |
| buffer | 8 | 8.60 | 8.57 | 6.42 | 0.995× | 7/18 | 0.764× | 0/18 |
| buffer | 10 | 8.55 | 8.49 | 7.52 | 0.998× | 9/18 | 0.898× | 0/18 |
| owned | 1 | 20.14 | 19.11 | 9.62 | 1.061× | 17/18 | 0.506× | 0/18 |
| owned | 2 | 20.15 | 18.77 | 10.09 | 1.064× | 17/18 | 0.538× | 0/18 |
| owned | 3 | 20.54 | 20.01 | 10.17 | 1.024× | 15/18 | 0.510× | 0/18 |
| owned | 4 | 20.58 | 20.32 | 10.37 | 1.020× | 16/18 | 0.511× | 0/18 |
| owned | 7 | 20.46 | 20.10 | 11.71 | 1.007× | 11/18 | 0.584× | 0/18 |
| owned | 8 | 20.54 | 20.11 | 15.16 | 1.027× | 15/18 | 0.754× | 0/18 |
| owned | 10 | 20.94 | 19.90 | 16.23 | 1.035× | 15/18 | 0.808× | 0/18 |
| name | 1 | 20.16 | 20.22 | 20.24 | 0.996× | 7/18 | 1.006× | 0/18 |
| name | 16384 | 218.99 | 219.64 | 215.04 | 0.991× | 8/18 | 0.968× | 0/18 |
| map | 16384 | 248.77 | 247.09 | 239.05 | 1.003× | 12/18 | 0.981× | 0/18 |
| widths | 256 | 894.8 | 927.9 | 1,279.2 | 0.968× | 2/18 | 1.380× | 0/18 |
| emit | 64 | 174.98 | 178.54 | 269.14 | 0.978× | 4/18 | 1.508× | 0/18 |
| negative | 256 | 934.5 | 934.7 | 1,929.9 | 0.996× | 6/18 | 2.053× | 0/18 |
| first | 64 | 526.25 | 525.56 | 549.25 | 0.995× | 8/18 | 1.057× | 0/18 |
| warm | 64 | 21.02 | 21.12 | 269.94 | 0.992× | 5/18 | 12.652× | 18/18 |

</details>

## Standalone results

The [standalone writer](../varint-size-20261212/output.rs) measures
**wall ns** per edit, with four executable placements 16 bytes apart,
three CPUs and four rotations per placement. Each block has 1,024
warmups then 600,000 calls. This application reserves 11 bytes for
reused output. The larger driver reserves the exact size. Linking and
surrounding code also differ. Forced inlining won 88/96 owned pairs at
one or two bytes and just 75/384 at longer widths. [Per-placement data](output.json)

| Bytes | Owned base | Trial | Wins | Reused base | Trial | Wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 25.69 | 22.98 | 43/48 | 8.88 | 7.94 | 44/48 |
| 2 | 24.95 | 23.06 | 45/48 | 9.01 | 8.17 | 44/48 |
| 3 | 23.04 | 24.02 | 11/48 | 9.60 | 9.37 | 32/48 |
| 4 | 23.23 | 23.98 | 9/48 | 9.70 | 9.40 | 33/48 |
| 5 | 22.76 | 23.68 | 4/48 | 10.02 | 9.79 | 30/48 |
| 6 | 22.77 | 24.07 | 9/48 | 10.13 | 9.84 | 34/48 |
| 7 | 22.19 | 23.80 | 7/48 | 10.31 | 9.98 | 42/48 |
| 8 | 22.98 | 23.68 | 12/48 | 9.88 | 9.46 | 36/48 |
| 9 | 22.95 | 23.95 | 12/48 | 9.87 | 9.61 | 36/48 |
| 10 | 23.05 | 23.78 | 11/48 | 9.76 | 9.55 | 35/48 |

The [forwarding driver](../unknown-encode-20261212/unknown.rs) edits
a three-byte ID after parsing no unknowns, one unknown varint, 32 copies
or eight groups. Each case ran four alternating orders per CPU with
200,000 iterations per block. Times are median **CPU ns**. Ir counts
instructions per operation. Both builds requested identical allocations.
Prost drops unknown fields so these comparisons use pbrs on both sides.
[Raw data](unknown.json)

| Operation | Unknowns | Base | Trial | Wins | Base Ir | Trial Ir | Calls / B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| size | none | 1.65 | 1.91 | 3/12 | 31 | 33 | 0 / 0 |
| size | one | 3.66 | 3.77 | 3/12 | 75 | 77 | 0 / 0 |
| size | many | 73.45 | 73.82 | 5/12 | 1098 | 1100 | 0 / 0 |
| size | groups | 43.71 | 45.64 | 3/12 | 666 | 668 | 0 / 0 |
| owned | none | 22.02 | 22.89 | 2/12 | 285 | 273 | 1 / 4 |
| owned | one | 24.66 | 23.58 | 11/12 | 391 | 379 | 1 / 7 |
| owned | many | 183.55 | 182.87 | 9/12 | 3308 | 3327 | 1 / 100 |
| owned | groups | 119.03 | 123.06 | 0/12 | 1932 | 1927 | 1 / 36 |
| reused | none | 9.41 | 10.64 | 0/12 | 125 | 131 | 0 / 0 |
| reused | one | 13.74 | 14.49 | 0/12 | 231 | 238 | 0 / 0 |
| reused | many | 174.55 | 182.53 | 1/12 | 3145 | 3152 | 0 / 0 |
| reused | groups | 107.92 | 113.94 | 0/12 | 1769 | 1776 | 0 / 0 |

## Next experiment

Check GN-02 and PK-28 ownership first. Use a private build of
[the serialization macro](../../../src/gen_support.rs) to isolate
the **owned** call site. Try a distinct output type for a freshly
allocated vector so `serialize` can specialize the writer without
changing the existing `encode` instantiation. Inspect the generated
machine code before timing. Preserve size limits, exact-slice checks,
optional zero, populated unknowns and code size as controls.

Stop early if instructions for one- or two-byte unchanged messages
rise over 1%, or a three-byte owned edit fails to save 2%. Require
the full instruction and allocation checks, plus owned improvements
across both applications and changing widths. Neither variant here
qualifies for shipment. Reflection, RPCs, official conformance and
production measurements remain separate [audit items](../../gap-audit.md).

## Replay

From the repository root, use Python 3.10 or newer to verify the
saved results. No compilation is required. The final command **exits
1 by design for these samples**. Check that the only reported
regressions are `buffer 1` and `buffer 2`.

```bash
repo=$PWD
proof=$repo/docs/evidence/inline-writer-20261212
reader=$proof/../unknown-encode-20261212
for part in before orders mixed sweep output; do
  python3 -B "$reader/edits.py" "$part" --data-dir "$proof" || exit 1
done
python3 -B "$reader/unknown.py" --data-dir "$proof"
python3 -B "$proof/hint.py"
python3 -B "$reader/edits.py" samples --data-dir "$proof"
```

## Rebuild locally

For a fresh run, use the paths above, at least three Linux CPUs,
GNU binutils and a linker that supports `--section-start`. Build
from the pinned baseline in scratch space. Keep separate target
directories until the plugin checks finish. The archived run reused
the [previous baseline](../unknown-encode-20261212/README.md)
after matching all exported benchmark sources and captured
[baseline costs](before.json) before editing. Paths, compiler versions
and linking can change hashes and timings.

```bash
base=703fb9115c1299bda0872e8deae7a6c271dd93cd
scratch=$(mktemp -d)
build=$proof/../varint-writes-20261212/build.sh
trial_tree() (
  set -eu
  export GIT_INDEX_FILE="$scratch/$1.index"
  git -C "$repo" read-tree "$base"
  git -C "$repo" apply --cached --unidiff-zero "$proof/$1.patch"
  git -C "$repo" write-tree
)
forced=$(trial_tree forced)
hint=$(trial_tree hint)
(
  set -euo pipefail
  test "$forced" = 66ff4ac04622c678ec35b5bb540f8ce6bc688414
  test "$hint" = e94b59b7657e5caf89610072e7127b9e6c008fe8
  cd "$scratch"
  mkdir runtime
  git -C "$repo" archive "$base" | tar -x -C runtime
  export CARGO_TARGET_DIR="$scratch/shared"
  bash "$build" "$repo" base "$base"
  python3 -B "$reader/edits.py" before --run
  mv target base-target
  bash "$build" "$repo" candidate "$forced"
  bash "$proof/plugins.sh" "$scratch/runtime"
  libc=$(find "$scratch/target/release" -name 'liblibc-*.rlib' -print -quit)
  (
    cd app
    bash "$proof/apps.sh" "$scratch/runtime" "$libc"
    python3 -B "$proof/check-emission.py"
    python3 -B "$reader/edits.py" output --run
    python3 -B "$reader/unknown.py" --run
  )
  bash "$proof/../scalar-encode-20261212/mixed.sh"
  # Keep the negative gate visible while collecting the other controls.
  python3 -B "$reader/edits.py" samples --run > gate.log || {
    grep '^Over 1% .*buffer' gate.log
  }
  tail -2 gate.log
  for part in orders mixed sweep; do
    python3 -B "$reader/edits.py" "$part" --run
  done
  mkdir regular
  (
    cd regular
    bash "$build" "$repo" candidate "$hint"
    bash "$proof/plugins.sh" "$scratch/runtime"
    (
      cd app
      bash "$proof/apps.sh" "$scratch/runtime" "$libc"
      python3 -B "$proof/check-emission.py" --regular
    )
    python3 -B "$proof/hint.py" --run
    cp ../samples.json .
    python3 -B "$proof/hint.py" --data-dir .
  )
  size base.cpu candidate.cpu regular/candidate.cpu
  nm -CS base.cpu candidate.cpu regular/candidate.cpu | grep 'codec_cases_proto::Id'
  for name in base candidate prost hint; do
    bin=$name
    peer=pbrs
    if [ "$name" = prost ]; then bin=base; peer=prost; fi
    if [ "$name" = hint ]; then bin=regular/candidate; fi
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="$name.flame" \
      "./$bin.cpu" "$peer" scalar 3 200000
    callgrind_annotate --auto=no --inclusive=no --threshold=100 "$name.flame" > "$name.txt"
  done
)
```
