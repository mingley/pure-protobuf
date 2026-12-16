# Measuring the client side of a slow first reply

This is the eight-slot subset of [RX-10q](../../rx-10q/README.md).
Use the same pinned [525860a](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3)
stock and instrumented binaries for all captures. Follow the
[RX-10q build](../../rx-10q/BUILD.md) first. Reuse the same shell and
output directory. A fresh directory is required for capture files.
Run from the repository root on Linux x86-64.

```bash
set -euo pipefail
d=docs/evidence/rx-10t/reader
python3 -B "$d/read_probe.py" "$out/reads.c"
cc -Wall -Wextra -Werror -O2 -fPIC -shared -pthread "$out/reads.c" -o "$out/reads.so"
taskset -c 0-3 python3 -B "$d/reader.py" capture "$out/build" "$out/reads.so" \
    "$out/smoke-raw.gz" --count 128 --blocks 1 --trace-only
python3 -B "$d/reader.py" compact "$out/smoke-raw.gz" "$out/smoke.gz"
python3 -B "$d/reader.py" report "$out/smoke.gz"
for name in results repeat; do
    taskset -c 0-3 python3 -B "$d/reader.py" capture "$out/build" "$out/reads.so" \
        "$out/$name-raw.gz" --count 2048 --blocks 6
    python3 -B "$d/reader.py" compact "$out/$name-raw.gz" "$out/$name.gz"
    python3 -B "$d/reader.py" report "$out/$name.gz"
done
```

## What the probe records

The [client probe](read_probe.py) wraps the pinned binary's `read`,
`recv` and `recvmsg` calls on its single loopback connection. It
timestamps calls with `CLOCK_MONOTONIC_RAW`, checks the fixture
arguments and stores syscall records and HTTP/2 frame metadata in
a preallocated temporary file. It copies no payload. Time reads, frame
parsing and recording may perturb scheduling. Only the trace arm uses
the observer.

The [replay](reader.py) checks byte counts and frame boundaries through
partial reads and writes. Frame metadata must match across sockets in
order. A final server GOAWAY may be unread. Every successful read must
end at or after the server begins the write supplying its last byte. The
sending thread can record its return later. A read can also start before
the write. The first payload byte and the end of the frame containing
the first complete gRPC reply can arrive in different reads. That frame
can carry several replies.

Each response boundary must join the matching stream ID. The
frame-completing read ends no later than the client's first decoded
reply. The trailer read ends by RPC completion. Capture and export
validate every stream. The compact archive retains each launch's
metrics, tail cutoff and selected calls. For every selected call,
`peers` lists the other stream IDs with first decodes strictly between
its frame read and first decode, plus their start and first decode
offsets in nanoseconds from the selected call's start. Work can
overlap, so counts across selected calls may include the same stream.
Offline replay checks these records and cannot recover discarded calls.

## Boundaries

Time from the server's frame-completing write return to the client's
first decoded reply has three parts. First comes any wait before the
matching read starts, then time inside that read, then the remaining
time to the decode marker. Clip each part to the interval after the
write return. A read or decode that finishes earlier contributes zero
to the corresponding part. The separate full read-to-decode interval
always starts at read return.

No timestamp marks kernel socket arrival, epoll readiness, HTTP/2
dispatch, or decoder entry. The first part can include network and
scheduling effects. The last part includes observer work, protocol
processing, other tasks and decoding. These are elapsed times.
