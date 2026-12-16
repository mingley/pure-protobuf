# Packed decoding in groups of four

**UK-07v · Held.** On the mixed message the [grouped decoder](groups.patch)
retired 3.70% fewer instructions but used less CPU than the original in
only **5 of 24 pairs on each core**. Keep the
[original kernel](https://github.com/mingley/pure-protobuf/tree/61b9ac333a13dc20ee761594c3d9d0b238ead1ab).
This experiment leaves the public slot layout unchanged.

## Fresh parse and drop

The [generated Rust caller](../read.rs) and [C upb 35.1](../read.c)
parse the same [Batch](../../kernel-packed/packed.proto) and release it.
Each case uses all 24 process orders of stock Rust, the same executable
again, grouped Rust and C. The first three columns of times are median
process CPU ns per parse. Ratios are medians of paired times. Above 1×
favors grouped Rust.

| Run | Input | Stock ns | Grouped ns | C ns | Stock / grouped | C / grouped |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| [CPU 2](focus/timing.jsonl) | 256 fixed32 | 219.88 | 220.73 | 81.39 | 0.9999× | 0.3705× |
| CPU 2 | 256 fixed64 | 230.22 | 225.26 | 102.53 | 0.9865× | 0.4333× |
| CPU 2 | Mixed | 1,441.65 | 1,493.27 | 922.35 | 0.9830× | 0.6197× |
| [CPU 1](all/timing.jsonl) | 256 fixed32 | 218.14 | 214.32 | 79.78 | 1.0187× | 0.3710× |
| CPU 1 | 256 fixed64 | 221.07 | 217.80 | 96.36 | 1.0122× | 0.4452× |
| CPU 1 | Mixed | 1,412.02 | 1,448.80 | 903.19 | 0.9718× | 0.6201× |

Mixed has 256 values per fixed-width array, plus a scalar, three packed
integers and a bytes field. No row above reached **1.5× C** in any pair.
On CPU 1, 16 doubles also slowed to 0.9774× stock / grouped. The
[checker](check.py) includes the repeat, short controls and batch p50
and p99 divided by batch size. Neither run recorded cgroup throttling.

## What changed

For a fresh array with a whole number of four-value groups, the candidate
fills a vector of four-slot arrays and flattens it. On 256 fixed64s the
[profile](profile.jsonl) went from 3,644 to 3,518 instructions per parse.
The [stock](base.jsonl) and [grouped](fast.jsonl) Rust allocation counts,
requested bytes and frees matched on 72 canonical inputs and
[189 split inputs](split.txt). Both Rust callers and C verified canonical
wire output. The split inputs start with odd counts and exercise the fallback.
The [test patch](groups-test.patch) covers fresh four- and eight-value
groups followed by a merge and incomplete tails around the group boundaries.
An isolated run passed 174 library tests and 54 kernel integration tests.

## Replay

From the repository root, the first two commands check the saved data
and reapply both patches without building. The optional rebuild uses the
[existing tools](../README.md#reproduce), Linux x86-64, Rust 1.100.0,
protoc 35.1 and the libupb sources from protobuf 4.35.1-release.
The original host was an AMD EPYC 9V74 with GCC 14.2. The archive SHA-256
was `4516741503130d19af8dbea7d2787943b2a5f400eac699f25d59962617164b08`.

```sh
d=docs/evidence/kernel-packed-decode/groups
work=$(mktemp -d)
python3 -B "$d/check.py"
bash "$d/replay.sh" "$work/pins" --patches

export UPB_INCLUDE=/path/to/libupb
taskset -c 2 bash "$d/replay.sh" "$work/run" --check
FOCUS_CPU=2 CPU=1 bash "$d/replay.sh" "$work/run" --capture
```

For the Rust tests, apply the checked files to a disposable source tree.

```sh
mkdir "$work/test"
git archive 61b9ac333a13dc20ee761594c3d9d0b238ead1ab | tar -xf - -C "$work/test"
cp -R "$work/pins/trial/." "$work/test/"
(cd "$work/test" && cargo test --offline --locked -p pbrs --lib --test upb_kernel --no-default-features --features std)
```
