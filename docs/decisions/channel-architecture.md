# Client routing and connection lifetime

A direct `Channel` connects to the configured destination. Use a
[resolver](../resolver-contract.md) for a changing list of addresses or
[service configuration](../service-config.md) for policy selection.
Retries can choose another endpoint. Keep the original call deadline and
record load against the endpoint that actually handled each attempt.

## Connection ownership

Start in [the pool](../../pbrs-grpc/src/client/pool.rs). A call gets a sender and a
`ConnectionRoute` for that attempt. Direct channels use a pool index, DNS
channels keep a weak reference to the selected slot, and balanced channels
keep the chosen endpoint. All three include the transport generation.
A late error can retire only that generation. Re-adding a removed WRR address
starts a fresh weight history.

[Resolver updates](../../pbrs-grpc/src/client/pool/resolved.rs) select a policy
and [balanced endpoint updates](../../pbrs-grpc/src/client/pool/balanced.rs)
keep each URI's authority and executor together. Removing a destination
cancels its pending dial. [Idle and age timers](../../pbrs-grpc/src/client/pool/timers.rs)
belong to the connection they were armed for. Accepted streams retain
their driver while a displaced connection drains.

[Dial admission](../../pbrs-grpc/src/client/pool/dials.rs) lets two attempts
race per slot generation. One caller can stop polling its future while
another finishes the handshake. A winner wakes queued callers and cancels
losers. One attempt may race multiple resolved addresses, so the limit
counts attempts per slot. Compare [Hyper's HTTP/2 connection pool][pool]
and [Go's duplicate suppression][singleflight].

## Health and load reports

With [client health checking][a17], a watched connection leaves rotation
until its first report. A missing health service permits calls.
[ORCA][a51] load reports are advisory. Out-of-band reporting replaces
per-call reports. A busy picker may skip a streaming trailer sample.

[Weighted round robin](../../pbrs-grpc/src/lb/wrr.rs) applies [A58][a58]
blackout and expiry. With fewer than two usable weights, peers get equal shares.
Otherwise a missing weight gets the mean. Eligibility changes invalidate
the schedule immediately. Weight refresh runs on demand with a 100 ms floor.
Equal weights use a cursor. Unequal weights use fractional carries inspired
by [gRPC-Go][go] and [gRPC C++][cpp]. The highest-weight endpoint accepts each visit, so a pick needs at most one pass over ready peers.

## What to measure

Test both service gaps and totals. [Interleaved WRR][iwrr] studies packet
service and [Helix §5][helix] schedules heterogeneous requests. Variable
RPC costs preclude inferring a latency bound from the number of picks.

Exercise [concurrent dials](../../pbrs-grpc/src/client/pool/tests.rs),
[health transitions](../../pbrs-grpc/tests/lb_health.rs),
[load reports](../../pbrs-grpc/tests/orca.rs) and
[weight changes](../../pbrs-grpc/src/lb/wrr/tests.rs). Compare a warm
connection separately from calls waiting for a handshake.

[Original channel design and proposed plugin interfaces](https://github.com/mingley/pure-protobuf/blob/ce06c7f649417833143bd3146c95f020b5094902/docs/decisions/channel-architecture.md)

[pool]: https://github.com/hyperium/hyper-util/blob/master/src/client/legacy/pool.rs
[singleflight]: https://github.com/golang/sync/blob/master/singleflight/singleflight.go
[a17]: https://github.com/grpc/proposal/blob/master/A17-client-side-health-checking.md
[a51]: https://github.com/grpc/proposal/blob/master/A51-custom-backend-metrics.md
[a58]: https://github.com/grpc/proposal/blob/master/A58-client-side-weighted-round-robin-lb-policy.md
[go]: https://github.com/grpc/grpc-go/blob/master/balancer/weightedroundrobin/scheduler.go
[cpp]: https://github.com/grpc/grpc/blob/master/src/core/load_balancing/weighted_round_robin/static_stride_scheduler.cc
[iwrr]: https://arxiv.org/abs/2003.08372
[helix]: https://doi.org/10.1145/3669940.3707215
