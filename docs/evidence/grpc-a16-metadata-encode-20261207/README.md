# gRPC binary log metadata encoding

This screen measures the public `GrpcLogEntry::encode` method on prebuilt owned
entries. The candidate writes metadata and its repeated entries into their
parent buffer after calculating their encoded lengths. The old writer builds
one temporary vector per entry and another for the enclosing metadata.

| Event and metadata | Requested allocations per encode, before → after | Requested bytes, before → after | Candidate/baseline process CPU, four blocks |
| --- | ---: | ---: | ---: |
| Server header, absent | 4 → 4 | 64 → 64 | 0.90–1.01 |
| Client header, absent | 10 → 10 | 263 → 263 | 0.98–1.06 |
| Trailer, absent | 8 → 8 | 184 → 184 | 0.99–1.05 |
| Server header, one present empty entry | 6 → 5 | 80 → 72 | 0.89–0.96 |
| Server header, one short ASCII pair | 11 → 6 | 200 → 144 | 0.69–0.72 |
| Client header, one short ASCII pair | 14 → 9 | 308 → 252 | 0.69–0.73 |
| Client header, four mixed pairs | 22 → 8 | 652 → 380 | 0.54–0.60 |
| Trailer, four mixed pairs | 21 → 7 | 629 → 357 | 0.62–0.70 |
| Server header, sixteen short binary pairs | 62 → 6 | 3482 → 932 | 0.26–0.29 |
| Server header, one 16 KiB binary pair | 12 → 6 | 65735 → 32895 | 0.56–0.59 |

The retained raw [timings](screen.tsv) and [allocation counts](heap.tsv) include
every trial. Timing uses two identical baseline binaries in two A/A blocks, then
baseline and candidate in four ABBA/BAAB blocks. Each invocation runs a
single-threaded child pinned to Linux CPU 1 on an AMD EPYC 9V74, with 100
warmup encodes before recording both wall and process CPU nanoseconds. Each
iteration encodes and drops a complete entry. Input allocation, entry
construction, filtering, sinks, I/O and transport are outside the timed loop.
Per-block ratios divide the mean per-encode CPU of each arm. One 16-pair A/A
control reached 1.65×, while all remaining A/A controls fell between 0.95×
and 1.06×. Small timing differences are unresolved. A preliminary
[complete timing capture](first-screen.tsv) before adding the UTF-8 oracle
fixture also showed lower CPU in all four blocks for the four-pair client,
sixteen-pair server and 16 KiB server records.

Allocation counting uses a separate build with `System` as allocator. Counts
include allocation and reallocation requests plus the submitted size of each
request. Live, peak and resident bytes were not measured. All totals at 512
encodes exactly doubled the totals at 256. Empty metadata keeps the same
allocation counts. The results apply to this record encoder.

## Wire check

The [oracle](oracle.py) compares the full bytes of both Rust encoders with
protoc 35.1 encoding independently constructed text-format entries. All 204
checks matched across client headers, server headers and trailers. Cases
include absence, a present empty entry, duplicates, zero-length key or value,
raw binary, UTF-8 string byte lengths, deterministic mixed records and lengths
around the 127/128 and 16383/16384 protobuf prefix transitions. The comparison
uses the official message schema vendored in the repository. [Pinned grpc-proto schema](https://github.com/grpc/grpc-proto/blob/813330824839bfdd3abc52f41807095c0de2ec19/grpc/binlog/v1/binarylog.proto)

## Replay

Use Linux x86-64, rustc 1.100.0, Python 3 and protoc 35.1 on PATH. Set
`PROTO_INCLUDE` to the matching protobuf well-known-type include directory.
Run from the repository. CPU 1 can be replaced by any single available CPU.

```sh
repo=$(pwd)
evidence="$repo/docs/evidence/grpc-a16-metadata-encode-20261207"
work=$(mktemp -d)
cp "$evidence"/*.py "$evidence"/probe.rs "$evidence"/candidate.rs.inc "$work"
cd "$work"
taskset -c 1 python3 build.py "$repo"
cmp before aa
taskset -c 1 python3 oracle.py "$repo"
taskset -c 1 python3 run.py screen.tsv
python3 summarize.py screen.tsv
```

The build compiles the complete public module at
`13ba60a169ec3288cc1675219181a0a1b8ee28fb` as an optimized library plus a
separate caller, with `opt-level=3`, one codegen unit, default target CPU,
and no LTO or debug info. The small auxiliary library contains the exact
`pbrs::rt::varint_len` implementation extracted from the same commit.
The [candidate function](candidate.rs.inc) reconstructs the measured source
and its digest is verified before compiling. The two control binaries were
byte-identical. The final measured release-mode callers had SHA-256 digests
`af96f8b1e1bbe6425832cc3e048b6b3502b0bb71d9e421010696955b2d64ff8a`
(baseline) and `40b639cc079ceeca5c3f70a8e568950bc5377d6c35d9e5351cb0e33f803de7e1`
(candidate). These are source-isolated encoder results. No whole-RPC
latency or throughput was measured.
