# Server acceptance, trailers and queued DATA

[Four patches, 640 windows](cases.md) · [Budgets, 216 windows](budgets.md) · [Method and replay](method.md) · [Patch summaries](samples.jsonl.gz) · [Budget summaries](budgets.jsonl.gz)

All four patches stay disabled. Every patch lost upload throughput
against both identical controls. Neither reader schedule solved
client overflow. Changing how many DATA frames can queue has a
separate cost in resource bounds.

## How the changes differ

| Patch | Independent check | Passing tests |
|---|---|---:|
| [accept](accept.patch.gz) | Reserve both stream handles while accepting the request. Drops in either order return credit and release reset quota. | 2,294 |
| [trailers](trailers.patch.gz) | Queue a marker for plain success until HPACK needs actual fields. Check exact decoded values with a blocked writer. | 1,122 |
| [readers](readers.patch.gz) | Yield when less than a quarter of the default framing budget remains, then at lower powers of two. | 1,123 |
| [spacing](spacing.patch.gz) | Retry every 512 units below a quarter, then below 256 units. No change to clients or the configured limit. | 1,125 |

The [accept counter](accept-count.patch.gz) measured two shared mutex
acquisitions before and one after. The [trailer counter](trailer-count.patch.gz)
measured 32 maps built before and two after, counting producer and encoder
together. Both versions replayed 30 cached blocks. See [counts](work.txt)
and [profiles](accept-profiles.json.gz). The marker trial predates the
[producer status correction](../status-trailers-20261222/). It still needs
to respect successful streams with custom fields.

## Why requests failed

A five-byte empty gRPC request in a non-final DATA frame costs 251
framing units. With 25,600 units and no reads, the 102nd such frame
exceeds the limit. A single socket poll can reach that point before
the application accepts its first request.

The [regression tests](red.txt) queued 120 ordinary requests. The
original driver failed with active readers. The first change allowed
immediate reads but failed when the application waited for seven
accepts. It had only given the accept loop six turns. The second
schedule passed both tests. Without credit it gives readers at most
14 turns and still enforces the same limit. A read can rearm the
threshold. Neither experiment reserves extra receive capacity.

## Fixed-client results

Each pair gives the median of eight within-block throughput ratios
against the first and second native controls. Higher is better.
The last column compares identical executables. [All results](cases.md)
include Tonic, CPU, latency and individual win counts. The compressed
summaries retain both CPU placements.

| Closed case | Accept | Trailers | Readers | Spacing | Repeat / base |
|---|---:|---:|---:|---:|---:|
| empty | 0.986 / 1.052 | 1.024 / 1.059 | 1.015 / 1.013 | 1.002 / 1.080 | 0.977 |
| unary | 1.024 / 1.097 | 0.960 / 1.020 | 0.991 / 0.979 | 1.025 / 1.053 | 0.970 |
| generated | 0.920 / 1.002 | 0.877 / 0.968 | 1.023 / 1.122 | 0.841 / 0.940 | 0.915 |
| tls | 1.033 / 1.093 | 0.988 / 1.008 | 0.952 / 1.031 | 0.978 / 1.048 | 0.953 |
| stream | 0.952 / 1.031 | 0.906 / 1.060 | 1.082 / 1.301 | 1.019 / 1.198 | 0.906 |
| upload | 0.994 / 0.910 | 0.947 / 0.964 | 0.915 / 0.899 | 0.913 / 0.990 | 1.119 |
| ping | 0.914 / 0.907 | 1.074 / 1.096 | 0.994 / 0.977 | 0.933 / 0.914 | 1.009 |

The identical controls differed by 11.9% on upload. With `readers`,
the stream throughput ratio was 1.082 against the first control but
only four of eight windows were faster. Server CPU per success rose
16.7% against that control. `spacing` lost 15.9% on generated unary
and 6.7% on ping-pong. The lock and trailer counts alone cannot
establish an end-to-end gain.

Each overload row below accounts for 250,000 offers from a fixed
Tonic client. A dispatched RPC can fail after a partial reply. A
client admission drop never reaches the server.

| Server | OK | Failed | Dropped by client |
|---|---:|---:|---:|
| Default | 186,900 | 27,560 | 35,540 |
| Default repeat | 193,163 | 19,410 | 37,427 |
| Readers | 207,087 | 0 | 42,913 |
| Spacing | 200,576 | 0 | 49,424 |
| Accept | 200,730 | 20,773 | 28,497 |
| Trailers | 192,299 | 19,130 | 38,571 |
| Tonic | 181,723 | 0 | 68,277 |
| Tonic repeat | 191,718 | 0 | 58,282 |

Both schedules also had zero dispatched failures at 6,500 offers/s.
Of 65,008 offers, `readers` dropped 22 and `spacing` dropped 538.
Of 192 scheduled windows across all loads, none passed both delivery
and lag checks. The failure counts describe this host and workload.
They cannot establish sustainable request rates.

## Varying the server limit and the client

[The separate budget study](budgets.md) uses a single optimized
binary, a fixed client in each block and three native server settings.
For these two-reply calls, Tonic's non-final request DATA costs 243
units. The native client ends the stream on the payload. See the
[calculation and single-call check](method.md#separating-the-data-budget-from-flow-control).

Each client offered 187,500 overload calls per server across six blocks.

| Server | Tonic failed | Tonic dropped | Tonic OK | Native failed | Native dropped | Native OK |
|---|---:|---:|---:|---:|---:|---:|
| Default | 13,477 | 27,301 | 146,722 | 0 | 31,338 | 156,162 |
| Default repeat | 11,426 | 28,168 | 147,906 | 0 | 27,205 | 160,295 |
| 65,536 | 0 | 36,749 | 150,751 | 0 | 28,124 | 159,376 |
| 8,388,608 | 0 | 38,876 | 148,624 | 0 | 29,832 | 157,668 |
| Tonic | 0 | 41,629 | 145,871 | 0 | 30,845 | 156,655 |
| Tonic repeat | 0 | 35,792 | 151,708 | 0 | 35,912 | 151,588 |

With the Tonic client both default runs had dispatched failures in
all six blocks. Of 13,477 and 11,426 failures, 1,747 and 1,023
respectively explicitly reported `too_many_data_frames`. The others
include calls lost when a connection closed. Changing the budget
alone removed all dispatched failures here. Neither the higher limits
nor the Tonic server delivered every offer. With the native client
there were no dispatched failures at any limit.

Tonic-client median p99 was 28.19 and 45.25 ms on the two default
runs, 64.62 ms at 65,536 and 52.65 ms at 8,388,608. A failed RPC can
complete quickly and a dropped offer has no latency sample. No
scheduled window out of 180 passed both checks. Keep the native
default. The experiment measures neither worst-case queue memory
nor steady-state capacity.

[Breakwater](https://www.usenix.org/system/files/osdi20-cho.pdf)
uses server queueing delay to adjust how much work clients may send.
The reader patches change when the server lets readers run. The
budget study varies the limit itself. In both, the measured
scheduling lag belongs to the client. Measuring time from
frame arrival to handler start would tell us whether a server queue
is responsible for a given latency spike.
