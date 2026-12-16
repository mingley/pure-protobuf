# Working on pure-protobuf

For current numbers, start with the [benchmark tables](docs/benchmarks/README.md). The [gap audit](docs/gap-audit.md) ranks the next experiments for the Google-generated kernel, native Rust bindings and reflection, and both gRPC endpoints. Each row names the evidence, a public test or comparison, and what would close the gap.

From the repository root, run `python3 scripts/plan-status.py --ready`, then `python3 scripts/plan-status.py --card <ID>`. Check current main, open work and the card's owner before choosing a task. Follow the [worker protocol](docs/plan/world-class/README.md#worker-protocol). Land one scoped increment and update its evidence, card and audit row with the tested revision, commands and remaining work. The [release procedure](docs/RELEASE.md) covers maintainer signing and publication.

When a new comparison replaces a published result, refresh the [benchmark overview](docs/benchmarks/README.md), [benchmark index](docs/benchmarks.md) and any matching [README rows](README.md#benchmarks) together. Link the tested revision, peer version, raw results and replay. Keep experiments that missed a control out of the current numbers.
