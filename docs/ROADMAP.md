# Roadmap

## Goal and next milestone

Make the cost of parsing, editing and serving a message predictable. The next
milestone is to close the [measured gaps](gap-audit.md) without losing
wire compatibility or exceeding the application's resource budget.

## Product scope and promotion

| Profile | Evidence needed before wider deployment |
| --- | --- |
| Core protobuf | Conformance for the claimed editions, compatibility with existing generated code and checks on supported toolchains |
| Bounded native gRPC service | Authenticated transport, verified limits, overload recovery, shutdown and peer interoperability |
| Dynamic fleet | The service checks plus discovery churn, policy updates, retry and load-balancing behavior |
| Tonic adapter | Supported Tonic versions, metadata and status behavior, compression and all four RPC shapes |

## Production qualification

A deployment claim applies to a named profile. Rehearse rollback, qualify
resource use for 24 hours and complete a seven-day controlled soak with
two independent adopter workloads before promotion. Track security
checks and maintainer commitments in the [release checklist](release-readiness.md).
The [benchmark contract](benchmark-contract.md) defines a separate standard
for comparative performance.

[Open tasks](../TODO.md) · [Previous milestones and acceptance criteria](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/ROADMAP.md)
