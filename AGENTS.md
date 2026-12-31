# Working on pure-protobuf

For current numbers, start with the [benchmark tables](docs/benchmarks/README.md). The [gap audit](docs/gap-audit.md) ranks the next experiments for the Google-generated kernel, native Rust bindings and reflection, and both gRPC endpoints. Each row names the evidence, a public test or comparison, and what would close the gap.

From the repository root, run `python3 scripts/plan-status.py --ready`, then `python3 scripts/plan-status.py --card <ID>`. Check current main, open work and the card's owner before choosing a task. Follow the [worker protocol](docs/plan/world-class/README.md#worker-protocol). Land one scoped increment and update its evidence, card and audit row with the tested revision, commands and remaining work. The [release procedure](docs/RELEASE.md) covers maintainer signing and publication.

When a new comparison replaces a published result, commit its per-block samples and point [charts.py](docs/benchmarks/charts.py) at them. Run it to redraw the charts and the tables beside them, then update the text on the [benchmark overview](docs/benchmarks/README.md), the full table for that area and the [evidence index](docs/evidence/README.md) together. Link the tested revision, peer version, raw results and replay. Keep experiments that missed a control out of the current numbers.

User guides live in [docs](docs/README.md). Give each page one task, in plain words. When a change alters setup steps, a default or a public API, update the guide in the same commit. [Contributing](CONTRIBUTING.md) has the writing rules.
