# SX Large child reads

**Held on December 16.** On `c1637bc` the [generator trial](cold.patch)
avoided creating a temporary wire window when merging an eager scalar
child held in cold storage. It removed 1,000 calls per Large read. Shared
read instructions fell from 4.078M to 3.991M (2.13%) and slice parse
and drop from 3.105M to 3.042M (2.03%). All 64 instruction and heap
controls and 16 retention comparisons held or improved.
[Before](large-base.svg) · [Trial](large-trial.svg)

| Large input, p50 change | [First](screen/repeat.jsonl) | [Repeat](idle/repeat.jsonl) |
| --- | ---: | ---: |
| Shared read | +0.95% | +0.56% |
| Slice parse and drop | −0.81% | −0.78% |
| Slice forward | +3.00% | +2.68% |
| Edit with children absent | +3.72% | +1.93% |
| Sparse shared forward | +0.82% | −0.89% |

Positive means slower. Each screen used 12 balanced triplets, including
two independent baseline processes, with 251 samples per process. The
first screen overlapped throttling. The second saw no new cgroup throttle
events and slice forwarding lost 11 of 12 pairs. Keep the current generator
and check the cost of forwarding before revisiting this approach.

Verify the retained data with `python3 -B docs/evidence/sx-record-read/check.py`.
For a fresh screen use the [SX setup](../sx-child-windows/README.md)
and `bash docs/evidence/sx-record-read/replay.sh /absolute/new/scratch 0`
with `SX_GRPC_DIR` set and a free CPU. The original inputs were reconstructed
and checked against the fixture hashes.
