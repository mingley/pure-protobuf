# Stack use when serving a streaming RPC

The bidirectional poll frame fell from **11,016 to 4,088 bytes** in an
x86-64 build. The server now consumes the existing inbound box directly
and constructs the response future at the await site. The suspended read
stays boxed. Inlining that read increased future sizes for large handlers.

December 16, 2026 · [SV-09b](https://github.com/mingley/pure-protobuf/commit/4af3a36f6e69553eca138524b21df6d1ce2b8ec2) · [Prior allocation change](../sv-09a/README.md)

| Method | Poll frame bytes | Instructions per call | Change |
| --- | ---: | ---: | ---: |
| Bidirectional | 11,016 → 4,088 | 27,749 → 26,550 | −4.32% |
| Client streaming | 4,456 → 4,376 | 25,463 → 25,165 | −1.17% |
| Server streaming | 5,576 → 5,144 | 27,352 → 27,051 | −1.10% |
| Unary | 3,976 → 3,576 | 22,671 → 22,427 | −1.07% |

[Frames](frame.jsonl) · [Copies](moves.jsonl) · [Callgrind](cg.jsonl) · [Before](base-bidi-32-54-0.svg) · [After](owned-bidi-32-54-0.svg)

The frame is the space reserved by the compiled poll function. Actual
thread stack use also depends on its callees. All 16 [100 KiB worker
checks](check.jsonl) passed. [Process-wide stack sampling](stack.jsonl)
peaked 96 bytes higher. Dispatch [future sizes](owned-layout.jsonl)
matched the [baseline](base-layout.jsonl) through 16 KiB handler payloads.
[Allocation medians](owned-count.jsonl) and requested bytes matched at both
54 and 1,024 bytes, retaining the previous handoff's savings.

## Timing uncertainty

The [first five pairs](time.jsonl) showed lower throughput on bidirectional
and upload calls. In [12 balanced triplets per method](triplets.jsonl),
we compared the candidate with two copies of the baseline. The paired
median throughput changes were +0.56% and +9.10%. The respective 95%
bootstrap intervals spanned −8.17% to +7.29% and −5.47% to +11.68%.
[All ten intervals](paired.jsonl) include zero, including server CPU,
p50 and p99. Throttling occurred in 16 of 610 cgroup periods. We retained
the stack and instruction reduction. Throughput and latency remain open.

## Reproduce

These local dev-loop checks isolate `server/rpc.rs` against `d42169f`.
The instruction counts use the slope between 32 and 128 complete RPCs
over three pairs. See [the preceding harness](../sv-09a/README.md) for
the build and tools. Verify the stored results first.

```sh
(cd docs/evidence/sv-09b && python3 -B gate.py && python3 -B paired.py | cmp - paired.jsonl)
export root=$PWD
d=$(mktemp -d)
cp -R docs/evidence/sv-09b/. "$d/"
(cd "$d" && TIME_RPC=1 bash replay.sh)
cargo test --locked -p pbrs-grpc --test sv09_streaming --test bidi_completion --test server_terminal_accounting
```

Omit `TIME_RPC=1` to skip timing on CPUs 0 and 3. Reverting the dispatch
change restores the previous copy boundaries and preserves the wire API.
