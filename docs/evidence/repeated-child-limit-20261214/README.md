# What happens at the fifth repeated message?

**Keep the current parser.** With five small messages at field 48 before a
4 KiB `bytes` field, pbrs requested **49,488 bytes** per shared parse and
Prost requested **384**. Both made two allocation calls. One trial cut
the request to 9,240 bytes but added allocations on longer lists. Another
cut it to 1,248 bytes but took 6–11% longer to parse this input.

These are local development measurements of `93d6b71` and Prost 0.14.4.
Both trials changed generated code in the test consumer only. Read the
saved results from the repository root with Python 3.10 or newer.

```sh
study=docs/evidence/repeated-child-limit-20261214
python3 -B "$study/report.py" --case sharehighafter5
python3 -B "$study/report.py" --case sharehighafter127 --repeat
python3 -B "$study/test_report.py"
```

## Which operations are faster?

Each child has a nonzero sequence number and an empty string. Both
parsers take a clone of the same reference-counted input. The sibling
field uses shared bytes on both sides. The table shows five children
before the payload. Ratios above one favor current pbrs.

| Operation | pbrs elapsed | pbrs CPU | Prost time ÷ pbrs time | Fifth-child trial time ÷ pbrs time |
| --- | ---: | ---: | ---: | ---: |
| Parse and drop | 160–180 ns | 160–180 ns | 0.97–1.02× | 1.06–1.11× |
| Parse and read all children | 177–188 ns | 177–188 ns | 0.85–0.88× | 1.05–1.11× |
| Parse, append and merge | 210–214 ns | 210–214 ns | 0.80–0.82× | 1.02–1.07× |
| Write into a reused buffer | 74–79 ns | 74–79 ns | 1.26–1.40× | 0.98–1.00× |

Reads sum sequence numbers and string lengths and check the payload
length. Writes cycle through 512 parsed messages, clear the output buffer
and encode the entire message. Both writers requested zero bytes in this
loop. Each implementation checks decoded values and canonical output
before measurement. `both` appends an empty child and then merges another
into the **same** parsed message. The oracle checks the edited output.

## Where did the trials lose?

The [four-child check](../repeated-child-growth-20261214/README.md)
can bound the reservation when the fourth child ends the run. If a fifth
tag follows, the parser estimates the count from all remaining bytes.
That estimate includes the unrelated payload.

| Input and operation at field 48 | Current | Cap at 128 | Check fifth | Prost |
| --- | ---: | ---: | ---: | ---: |
| 4, parse | 2 / 1,032 | 2 / 1,032 | 2 / 1,032 | 1 / 128 |
| 5, parse | 2 / 49,488 | 2 / 9,240 | 2 / 1,248 | 2 / 384 |
| 6, parse | 2 / 49,560 | 2 / 9,240 | 2 / 49,560 | 2 / 384 |
| 127, append then merge | 2 / 56,832 | 3 / 27,672 | 2 / 56,832 | 7 / 16,256 |
| 128, append | 2 / 56,904 | 3 / 27,672 | 2 / 56,904 | 7 / 16,256 |
| 129, parse | 2 / 56,904 | 3 / 27,672 | 2 / 56,904 | 7 / 16,256 |
| 256 without payload, append then merge | 3 / 46,032 | 4 / 64,536 | 3 / 46,032 | 8 / 32,640 |

Each cell gives allocation calls / total requested bytes, including
reallocations. Peak memory and resident memory are separate measures.

- **Cap at 128.** [Limiting the hint](cap.rs.inc) reduced requests in
  76 of 108 cases. Calls increased in 31 and bytes increased in four.
  At 127 children, either edit alone fit. Combining them exposed growth.
  Compare the [current](current/sharehighafter129.svg) and
  [capped](cap/sharehighafter129.svg) instruction profiles at 129.
- **Check fifth.** [Looking past a short fifth length](fifth.rs.inc)
  leaves room for five children, ten more after the sibling and both
  edits. Calls stayed flat and 21 cases requested fewer bytes. At five
  children, Callgrind instructions per parse rose from
  [1,933](current/sharehighafter5.svg) to [2,129](fifth/sharehighafter5.svg).
  The `malloc` under vector reservation accounted for 135 of the extra
  196 instructions on this host. At field 1 the total rose from 1,887
  to 1,935. Six children still triggered the original estimate.

Next, compare growth after a short prefix with the first edit after a
split. Include 5 + 10 and 5 + 16, a fifth length of 128 and 256 children
without a sibling. Check the completed prefix on malformed input.

## Rebuild and measure

Use Linux with two available CPUs, Rust 1.100.0, protoc 35.1, Valgrind
3.24, Bash, GNU sed and `taskset`. The timing script reads
`nr_throttled` from `/sys/fs/cgroup/cpu.stat`. The build extracts the
pinned code to a fresh directory. Replace CPU IDs 1 and 4 with your own.

```bash
set -euo pipefail
study="$PWD/docs/evidence/repeated-child-limit-20261214"
work=$(mktemp -d)
cd "$work"
bash "$study/build.sh"
python3 -B "$study/screen.py" > screen.json
python3 -B "$study/time_cases.py" 1 4 > times.json
python3 -B "$study/time_cases.py" 1 4 > repeat.json
python3 -B "$study/report.py" --results . --case sharehighafter5
python3 -B "$study/report.py" --results . --repeat
```

The [allocation and instruction data](screen.json.gz) use 1,000
iterations per operation after warmup. Callgrind counts instructions
inside `packed_window` in the timing executable. Allocation counters
use a separate executable. The [first](times.json.gz) and
[second](repeat.json.gz) runs each use eight four-way blocks per CPU.
The order is randomized then reversed for the next block. Results span
the four CPU/run medians of paired timings. Each sample includes 32,768
operations for small lists or 4,096 for 32 or more children.

The report also prints read and write p50 and p99 from 4,096 individual
samples per CPU and run, including clock overhead. This shared AMD EPYC
9V74 host used glibc 2.41 and reported no cgroup throttling during the
timings. CPU isolation, other allocators and other schemas remain untested.
