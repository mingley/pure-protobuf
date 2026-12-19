# When to dispatch a handler to a worker

The default multithreaded server [polls a call once](../../pbrs-grpc/src/server/connection/parallel.rs)
on the connection. Immediate completion saves a task allocation and a
scheduler handoff. A suspended call keeps its pinned state and moves to a
worker. [RPC execution](grpc-execution.md) describes how cancellation,
deadlines and lease release work in each mode.

One poll can be expensive. Run CPU-intensive or blocking operations on a
separately bounded executor. Test a quick RPC beside a stalled handler,
a cancelled worker during shutdown and a stream waiting for send credit.
Include time to the first reply and the slowest completions when comparing
dispatch policies.

The [September profile](https://github.com/mingley/pure-protobuf/blob/ce06c7f649417833143bd3146c95f020b5094902/docs/decisions/server-dispatch.md)
describes the earlier per-RPC spawn policy. It predates this scheduler.
