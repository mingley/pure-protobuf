# Roadmap

The goal is to make the cost of parsing, editing and serving a message
predictable. This page says what comes next and what each use needs before we
recommend it for wider deployment.

## Next milestone

Close the [measured gaps](gap-audit.md) without losing wire compatibility and
without exceeding the memory limits an application sets. [Open work](../TODO.md)
lists the current priorities.

## What each use still needs

| Use | Evidence needed before wider deployment |
| --- | --- |
| Protobuf messages | Conformance for the claimed editions, compatibility with existing generated code, and checks on supported toolchains |
| A native gRPC service with fixed limits | Authenticated transport, verified limits, recovery from overload, shutdown, and interoperability with other implementations |
| A fleet that changes at run time | The service checks, plus changing addresses, policy updates, retries and load balancing |
| The Tonic adapter | Supported Tonic versions, metadata and status behavior, compression, and all four call shapes |

## Production qualification

A deployment claim applies to one of the uses above. Before promotion it needs:

- a rehearsed rollback
- 24 hours of resource testing
- a seven-day controlled soak with two independent adopter workloads

The [release checklist](release-readiness.md) tracks security checks and
maintainer commitments. The [benchmark contract](benchmark-contract.md) sets a
separate standard for performance comparisons.

## Next steps

- [Implementation status](status.md): what works today
- [Open work](../TODO.md): what is being improved
- [Previous milestones and acceptance criteria](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/ROADMAP.md)
