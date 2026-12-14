# Five child messages next to a large payload

**The same message can cost 888 or 49,488 requested bytes to parse.**
In this generated pbrs consumer, a 4 KiB byte field before five children
took three allocation calls. Putting it last took two calls but reserved
far more space. Prost requested 384 bytes in two calls in either order.
Test the order your producer sends. If you reuse a batch, see [how to
release the list](../../guides/codegen.md#reuse-or-release-a-list-of-messages).

The parser still uses the [existing estimate](../../../src/codegen/parse.rs).
An experimental change reduced the 49,488 bytes to **528**. With children
on both sides of the payload, the same change made parsing slower.

## Compare the results

These are local dev-loop measurements of [`8a7e12c`](https://github.com/mingley/pure-protobuf/commit/8a7e12c59a6ec8227a3cf340649517a4ec306bc5)
and Prost 0.14.4. Each cell gives calls / requested bytes per parse.
Counts include the full new size on reallocation. They exclude the
caller's input and do not measure resident memory.

| Children before + after the payload | Current pbrs | Sibling trial | Prost |
| --- | ---: | ---: | ---: |
| 0 + 5 | 3 / 888 | 3 / 888 | 2 / 384 |
| 5 + 0 | 2 / 49,488 | 2 / 528 | 2 / 384 |
| 5 + 0, 64 KiB payload | 2 / 786,768 | 2 / 528 | 2 / 384 |
| 5 + 0, borrowed slice | 3 / 53,600 | 3 / 4,640 | 3 / 4,480 |
| 5 + 10 | 2 / 50,064 | 2 / 1,680 | 3 / 896 |
| 5 + 16 | 2 / 50,424 | 2 / 2,400 | 4 / 1,920 |
| 5 + 16, fifth child spans 128 bytes | 3 / 52,132 | 3 / 2,524 | 5 / 2,044 |

The default here is shared input, a 4 KiB payload at field 9 and children
at field 48. Both libraries receive equivalent input and use `Bytes` for
the payload. In the split cases, an append followed by a merge on the
same message fit the trial's initial allocation. Over 151 input and
operation pairs, requested bytes fell in 59. Calls never changed.

### Why keep the old estimate?

The [trial](sibling.rs.inc) looks past five consecutive children. If a
different length-delimited field follows, it skips over that field using
its encoded length. It caps the original hint at seven slots plus the
maximum number of children that fit in the remaining bytes. Seven covers
the first five and two edits. Only the ordinary merge loop consumes input.

The table shows **elapsed time divided by current pbrs time**. Below one
is faster. Each range spans both captures and both CPU assignments.
The current and Prost columns use the same blocks as the sibling trial.

| Operation | Current pbrs | Trial / current | Prost / current |
| --- | ---: | ---: | ---: |
| 5, parse | 160–173 ns | 0.939–1.002 | 0.963–1.009 |
| 5, parse and read | 174–180 ns | 0.956–1.004 | 0.833–0.890 |
| 5, write into a reused buffer | 82–85 ns | 0.972–1.028 | 1.309–1.337 |
| 5, parse then append and merge | 208–232 ns | 0.915–0.969 | 0.662–0.707 |
| 5 + 10, parse | 273–290 ns | 1.004–1.046 | 0.992–1.062 |
| 5 + 16, parse | 345–358 ns | 1.035–1.124 | 1.030–1.096 |
| 5 + 16, parse then append and merge | 400–425 ns | 1.021–1.037 | 0.954–1.011 |

For five children, instructions per parse fell from
[1,933](current/sharehighafter5.svg) to [1,830](sibling/sharehighafter5.svg).
With 16 more after the payload, they rose from
[4,603](current/sharehighsixteen5.svg) to [4,954](sibling/sharehighsixteen5.svg).
The split took longer in every CPU and run median.

Two controls help narrow the next change.

- [Borrowing the list](borrow.rs.inc) once after its first push raised
  the split count to 4,676. Combining the borrow and sibling trials
  raised it to 4,967. Both stopped at the instruction check.
- Forcing `Repeated::push` inline lowered that count to
  [4,224](inline/sharehighsixteen5.svg). For 256 children without a
  payload, instructions fell 12%. Elapsed time rose 1.8–3.2% in the first
  capture and ranged from 0.9% faster to 1.0% slower in the repeat.

Next, try limiting the estimate **only if the sibling ends the message**.
Compare the extra length check on split inputs and keep the six-child and
[long-list edit controls](../repeated-child-limit-20261214/README.md).
The trial still overestimates runs of six or more.

## Replay or rebuild

From the repository root with Python 3.12, inspect the [first capture](samples.json.gz)
or [repeat](repeat.json.gz) without a Rust build.

```sh
study=docs/evidence/repeated-child-sibling-20261214
python3 -B "$study/report.py"
python3 -B "$study/report.py" --case sharehighsixteen5 --repeat
python3 -B "$study/report.py" --case sharehighafter5 --tails
python3 -B "$study/test_report.py"
```

Use `--case all` for every input. The report prints elapsed and process
CPU time separately. Each range spans two runs on each of two CPUs.
Each point is a median over eight paired blocks in shuffled then reversed
order. Each block measures 32,768 operations or 4,096 for lists of 32
or more. The read sums sequence numbers, string lengths and payload
length. The write cycles through 512 parsed messages. The individual
read and write p50 and p99 use 4,096 samples including clock overhead.
Timing uses a separate build from allocation counting. All four timing
runs per trial reported zero cgroup throttle events.

To collect new results, use a checkout containing the pinned commit,
Rust 1.100.0, protoc 35.1, Valgrind 3.24, GNU sed and Linux with cgroup v2.
The [build](build.sh) prepares an isolated generated consumer. All
[measurements](measure.py) check canonical output against Prost. The
original host was a shared AMD EPYC 9V74 with glibc 2.41. Replace CPU
IDs 1 and 4 with two available on your machine.

```bash
set -eo pipefail
study="$PWD/docs/evidence/repeated-child-sibling-20261214"
work=$(mktemp -d)
cd "$work"
bash "$study/build.sh"
python3 -B "$study/measure.py" 1 4 > results.json
python3 -B "$study/report.py" --results results.json
python3 -B "$study/measure.py" 1 4 > repeat.json
python3 -B "$study/report.py" --results repeat.json
```
