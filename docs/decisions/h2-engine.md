# Why keep an h2-based engine?

Keep the [embedded HTTP/2 backend](pbrs-h2.md) behind the transport adapter.
A new protocol engine would have to reproduce flow control, stream state,
HPACK synchronization and shutdown behavior across independent peers.
Changes to framing and scheduling can be measured in the current engine.

In September 2026, a [loopback profile](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/h2-costs.md)
attributed 0.8–1.3% of instructions to h2 internals in two small RPCs.
That measured self time. It excluded time waiting on locks, the scheduler
and the socket. It cannot predict the cost of the current backend.

Revisit replacement if a matched profile identifies at least 15% removable
cost in a primary workload, if shared state prevents the required scaling,
or if protocol correctness needs a different implementation. Hold the
codec and peer fixed. Vary connection count separately from concurrency.
Measure both endpoints and retain the [compatibility and resource checks](pbrs-h2.md#validate-transport-changes).

[Original decision and alternatives](https://github.com/mingley/pure-protobuf/blob/ce06c7f649417833143bd3146c95f020b5094902/docs/decisions/h2-engine.md)
