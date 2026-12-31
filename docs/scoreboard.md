# Performance targets

What we aim for, and how a change earns its place. These are goals, not
results. No area has met the [qualification
requirements](benchmark-contract.md#product-performance-targets) yet. The
[current numbers](benchmarks/README.md) are local measurements.

## Product goals

Each workload counts on its own. A win in one does not offset a loss in
another.

| Area | Target for each workload |
| --- | --- |
| Google kernel | At most two thirds of C upb and C++ CPU per equivalent operation |
| Generated Rust | At most two thirds of Prost time per equivalent operation |
| Native gRPC | At least 1.5× Tonic throughput at the same error and p99 limits, and at most two thirds of Tonic p50 and p99 at equal offered load |

### Generated bindings and reflection

Compare fresh messages, cached writes and edits separately. Include full
field reads, allocation counts and retained input. Reflection uses a separate
dynamic peer. See the [category register](../bench/scoreboard/categories.json).

## Win rules

For local tuning, look for at least 2% fewer instructions or allocations
on targeted operations with correctness checks green. Investigate primary
regressions above 1% for codecs or 2% for RPCs. CI performance remains advisory.

For a comparative claim, report the peer, inputs, versions, host, error budget
and intervals. The contract requires dedicated x86-64 and arm64 hosts,
at least five paired runs in randomized order and 95% intervals.

## Next steps

- [Results at a glance](benchmarks/README.md)
- [Current gaps](gap-audit.md)
- [Earlier qualification records](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/scoreboard.md)
