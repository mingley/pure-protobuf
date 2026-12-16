# Closed upload buffers

For a closed client queue, reserving the queued length avoids growing the
drain buffer. A live sender or outstanding permit still takes the streaming
path. The length never limits how many items can be received.

The December 16 loopback probe changed only `pbrs-grpc/src/stream.rs`
from `c1637bc` to `a1ee165`. It measured client allocation requests across
[48 cells](paired.jsonl) with three paired runs each, 11,520 measured RPCs
per version. Each run used 32 or 128 RPCs and 54 or 1,024 byte inputs.

| Queued messages | Fewer allocations per RPC | Fewer requested bytes per RPC |
| ---: | ---: | ---: |
| 1 | 0 | 216 |
| 4 | 0 | 0 |
| 5 | 1 | 504 |
| 16 | 2 | 864 |

These are median paired savings for upload and bidirectional RPCs.
Two four-message controls differed by under 0.25%. [Eleven more
pairs](control.jsonl) at each affected cell gave equal medians.
Unary, download and live-stream controls were unchanged. CPU moved
both ways in the [screen](cpu.txt) and [repeat](cpu-repeat.txt).
Requested bytes measure allocator traffic, independent of retained memory
and throughput. [Before](base-upload-32-54-16-0.svg) ·
[After](candidate-upload-32-54-16-0.svg)

From this directory, verify the retained samples or run the Linux probe
with Rust 1.100.0, Python, Valgrind and the locked dependencies cached.

```sh
python3 -B check.py | diff -u paired.jsonl -
export root="$(git rev-parse --show-toplevel)"
out=$(mktemp -d)
cp *.sh *.py *.patch "$out/"
(cd "$out" && bash compare.sh && bash cpu.sh && bash cpu-repeat.sh)
```
