# Previous benchmarks

The [current table](benchmarks/README.md) covers a short reproducible set of
operations. The following broader studies are frozen at the December 17, 2026
checkout. Their numbers apply to the revisions listed in each study.

| Study | Contents |
| --- | --- |
| [Codec and RPC tables](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md) | All 140 generated Rust comparisons, Google kernel, reflection, SX and gRPC |
| [Methods and controls](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/running.md) | Original commands, peer versions and measurement scope |
| [Workload index](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks.md) | Per-operation results and rejected trials |
| [Earlier campaigns](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks-history.md) | Historical transport, codec and build comparisons |

To run an old command, use a separate checkout so paths resolve against the
matching drivers and inputs. This requires a clone containing the commit.

```sh
git worktree add --detach ../pbrs-history 770d5d517f6d66dfc16f949641f1fa327c694e0a
cd ../pbrs-history
python3 -B docs/benchmarks/targets.py --summary
```
