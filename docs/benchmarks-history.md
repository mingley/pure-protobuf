# Previous benchmarks

Results from earlier releases, kept so that old claims can still be checked.
Each applies only to the revision it names. For today's numbers, see
[results at a glance](benchmarks/README.md).

| Study | Contents |
| --- | --- |
| [December 18 comparisons](https://github.com/mingley/pure-protobuf/blob/b9cba930c76e5b804f35cc17a978ac4ef580233e/docs/benchmarks/README.md) | Generated Rust, kernel allocation counts and endpoint placement controls |
| [Codec and RPC tables](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md) | All 140 generated Rust comparisons, Google kernel, reflection, SX and gRPC |
| [Methods and controls](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/running.md) | Original commands, peer versions and measurement scope |
| [Workload index](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks.md) | Per-operation results and rejected trials |
| [Earlier campaigns](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks-history.md) | Historical transport, codec and build comparisons |

## Replay an old result

Use a separate checkout, so the paths match the scripts and inputs of that
time. You need a clone that contains the commit.

```sh
git worktree add --detach ../pbrs-history 770d5d517f6d66dfc16f949641f1fa327c694e0a
cd ../pbrs-history
python3 -B docs/benchmarks/targets.py --summary
```

## Next steps

- [Find a current result by question](benchmarks.md)
- [Every study](evidence/README.md)
