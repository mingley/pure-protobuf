# gRPC history

Earlier comparisons between builds of `pbrs-grpc`, and checks made while fixing
bugs. For the current results, see [gRPC: full results](grpc.md), which also
explains the terms.

## Longer checks against the previous native build

The [earlier comparison](../evidence/scheduling-20261219/endpoints/cases.md)
used d8cc6f77 as Before and 445189af as the candidate.

[Eight more blocks](../evidence/scheduling-20261219/endpoints/long.csv) used Prost,
64 warmups and four combinations of previous and current native peers.
The first three deltas compare rates with Before. Changing just one
endpoint leaves the opposite end at Before. Wins count blocks where
changing both helped. CPU compares both pairs on equal call counts,
including warmup. Positive CPU values mean more work.

| Work | Calls per cell | Server only | Client only | Both | Wins | Client CPU | Server CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 32,768 | +3.7% | +2.6% | +10.4% | 7/8 | −9.6% | −1.6% |
| Server × 128 | 4,096 | −10.0% | +4.9% | +20.4% | 5/8 | −0.2% | −15.3% |
| Client × 8 | 32,768 | +1.9% | −14.9% | −2.6% | 4/8 | −0.7% | −2.9% |
| Client × 128 | 4,096 | −8.8% | +25.3% | −2.0% | 4/8 | −1.7% | +6.5% |
| Ping-pong × 8 | 8,192 | −0.4% | +0.2% | −5.7% | 3/8 | +4.3% | +11.1% |
| Pipelined × 128 | 4,096 | +7.3% | +2.9% | +1.0% | 5/8 | +18.0% | −10.6% |

Unary gained 7.7% in six blocks and 10.4% in the longer run. Ping-pong
moved from +22.7% to −5.7%, and 128 replies from −10.3% to +20.4%.
For 128 uploads, the longer run gained 25.3% when changing only the client
but lost 8.8% when changing only the server. The pair lost 2.0%.
These runs include [correctness changes](../evidence/scheduling-20261219/README.md#http2-regression-checks).
The [earlier same-binary controls](../evidence/upload-20261219/cpu)
show substantial shared-host variation. We cannot attribute the deltas
to an individual change.

These longer runs predate the [indexed admission queue](../evidence/scheduling-20261219/admission-queue/indexed/).
The table below compares 9e188dc0 with 48abf11b on a saturated connection
model including the stream locks. Times are ns per waiter. Each ratio is
a paired median over ten blocks. See [all 28 cases](../evidence/scheduling-20261219/admission-queue/indexed/guarded/release/cases.md)
and the [fat LTO repeat](../evidence/scheduling-20261219/admission-queue/indexed/guarded/lto/cases.md).

| Waiting callers | Operation | Before | Indexed | Speedup |
| ---: | --- | ---: | ---: | ---: |
| 1 | Fill and drain | 63.0 | 50.7 | 1.220× |
| 8 | Cancel and replace | 26.6 | 27.4 | 0.988× |
| 1,024 | Fill and drain | 303.3 | 37.2 | 8.505× |
| 1,024 | Repoll | 36.2 | 9.8 | 3.695× |
| 1,024 | Replace task | 34.6 | 25.9 | 1.345× |
| 1,024 | Cancel and replace | 650.1 | 29.1 | 21.957× |

## gRPC-Web trailer frames

The [Web encoder](../evidence/status-trailers-20261222/#web-trailer-allocations)
now returns static bytes for plain success. The 21-byte frame went
from five allocation requests to zero. With repeated metadata the
137-byte frame went from 13 to eight. The 8,681-byte frame fell from
40,347 to 14,995 requested bytes. Counts include reallocations and
exclude base64 conversion and transport.

## Native server with a fixed Tonic client

The [status correction](../evidence/status-trailers-20261222/#native-server)
preserves producer fields. These closed-loop rates are medians of
eight short local runs. The last four columns are medians of paired
ratios from the same blocks. The two old server controls are identical.
Higher throughput and lower p99 help.

| Closed case | Native RPC/s | Tonic RPC/s | vs before | vs repeat | vs Tonic | p99 vs Tonic |
|---|---:|---:|---:|---:|---:|---:|
| empty | 13,797 | 13,118 | 1.002 | 1.028 | 1.016 | 0.926 |
| unary | 34,122 | 31,944 | 0.937 | 1.030 | 1.112 | 0.939 |
| generated | 34,347 | 30,905 | 1.064 | 1.049 | 1.114 | 0.975 |
| tls | 32,364 | 30,177 | 1.065 | 0.988 | 1.057 | 0.958 |
| stream | 40,542 | 41,501 | 0.977 | 1.020 | 0.998 | 0.962 |
| upload | 33,086 | 28,703 | 1.035 | 0.973 | 1.166 | 0.939 |
| ping | 7,350 | 7,464 | 1.009 | 1.080 | 1.030 | 1.068 |

Prost 0.14.4 throughout except the native generated servers, which
use pbrs. Tonic 0.14.6 served the comparison and drove every arm.
Ping-pong had a lower raw rate than Tonic but a higher paired ratio.
Unary, TLS, stream and upload changed direction between controls.
None of the 96 [scheduled windows](../evidence/status-trailers-20261222/cases.md)
met the delivery and lag requirements. The corrected server lost
19,819 dispatched calls under overload and its client dropped 35,167
of 250,000 offers. Tonic lost no dispatched calls but dropped 49,062.

## Server DATA accounting

In a [separate comparison](../evidence/server-readers-20261222/#varying-the-server-limit-and-the-client)
each client offered 187,500 two-reply calls per server under overload.
With the Tonic client the two native default runs lost 13,477 and
11,426 dispatched calls. A 65,536-unit limit and Tonic's 8,388,608-unit
allowance removed dispatched failures but dropped 36,749 and 38,876
offers before dispatch. The native client had no dispatched failures at
any limit. It ends the stream on the short DATA frame. None of the 180
[scheduled windows](../evidence/server-readers-20261222/budgets.md)
met both delivery and lag requirements. Production limits are unchanged.

## Client response registration

The [registration fix](../evidence/registration-20261220/) allows a
waker to reenter the connection during cloning. In eight paired
dev-loop blocks against a fixed Tonic server, upload throughput was
0.957× the old client and 0.930× its identical repeat. TLS was
0.967× and 0.977×. Unary p99 rose 8.0% against the first control and
0.6% against the second. The [ten cases](../evidence/registration-20261220/cases.md)
include CPU, tail latency, placements and all drops. No scheduled
window met both the lag and delivery requirements. Overload p99 was
1.830× Tonic's. This change fixes a deadlock risk.

## Next steps

- [gRPC: full results](grpc.md)
- [Experiments that stayed disabled](experiments.md)
- [Every study](../evidence/README.md)
