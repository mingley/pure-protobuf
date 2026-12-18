# Cross-stack benchmark scenarios

These scenarios extend the [cross-stack matrix](../../../docs/evidence/stack-matrix-sb11.md).
They are local validation tools, with explicit gaps before a claim campaign.

| Goal | Example from the repository root | Read the result as |
|---|---|---|
| Check connection-scale plumbing | `./scripts/stack-matrix.sh --scenario conn-scale-idle --smoke --server-peers native` | A small ladder diagnostic; inspect every cell's status |
| Check overload accounting | `./scripts/stack-matrix.sh --scenario extended-overload --smoke --server-peers native` | Accounting/recovery evidence for the supported peer and shape |
| Check the runners without launching peers | `python3 bench/stack-matrix/scenarios/conn_scale.py --self-test` and `python3 bench/stack-matrix/scenarios/extended_cells.py --self-test` | Logic checks, not live performance measurements |
| Execute frozen echo orders | `python3 bench/stack-matrix/run.py --scenario bench/stack-matrix/scenarios/grpc-bench-echo.json --scenario-smoke` | All frozen repeats execute; claim eligibility still requires independent evidence |

Only `fail` makes the scenario runners exit nonzero. A zero exit can therefore
contain `invalid`, `unsupported`, or `not_run` cells. Read those statuses before
calling a requested matrix complete. No scenario here is a leadership result
merely because its smoke command passed. For extended scenarios,
[check scheduling lag](#check-scheduling-lag-before-comparing-timings) on each cell.

## SB-12 connection scale

Measures connection scale, memory per connection/stream, and handshake
rate for `pbrs-grpc` (peer `native`) and the SB-11 peers. Runner:
[`conn_scale.py`](conn_scale.py), invoked via
`scripts/stack-matrix.sh --scenario <name>`.

## Scenarios

| File | Kind | Scoreboard | Claim ladder |
|---|---|---|---|
| `conn-scale-idle.json` | idle-conn RSS/conn | D5 | 1k / 10k / 100k idle conns |
| `conn-scale-active-streams.json` | active-stream RSS/stream | D5, C6 | 1k / 10k / 100k held bidi streams |
| `conn-scale-tls-handshake.json` | TLS handshakes/s/core | D6, C7 | 2000 handshakes x 3 reps, 1 CPU |
| `conn-scale-storm.json` | storm accepts/s | D6 | 10 s burst x 3 reps |

Cell order is frozen: peers in file order x ladder ascending. Every
scenario keeps `repeats: 3`; the runner refuses memory kinds with fewer
(accept 2).

## Method in one paragraph

One fresh server per ladder point, spawned with the exact SB-11 argv and
pinning (`run.server_command`, `pin.wrap`). The opener is peer-agnostic
stdlib Python: TCP (+TLS with a verifying client) connect, HTTP/2 client
preface, wait for server SETTINGS, hold. Each memory point starts with a
discarded full-shape warmup round (first-touch allocator/runtime growth
otherwise lands in repeat 1), then 3 measured repeats. Storm workers
hold a bounded rotating pool so fd use stays flat at any rate. Idle RSS/conn is
`(loaded-baseline)/established` per repeat, median over repeats (accept
2); streams add held-open `FullDuplexCall` HEADERS (no `END_STREAM`, no
`DATA`) and divide the idle->streams delta by streams held. Claim
analysis should use the slope across ladder points (1k->10k->100k), not
just per-point delta/N, since fixed costs dominate small N. Handshake
rate is completed full handshakes over wall time divided by pinned CPUs.
Storm rate counts only preface-roundtrip-established connections, so it
is the accept+handshake-processing rate, not SYN acceptance.

## Accept evidence

- **Accept (1)**: every report embeds `os_limits` (RLIMIT_NOFILE/NPROC,
  Linux `fs.file-max`, `fs.nr_open`, `somaxconn`, `ip_local_port_range`,
  `tcp_max_syn_backlog`, `tcp_tw_reuse`; Darwin `kern.maxfiles*`,
  `kern.ipc.somaxconn`, portrange). Preflight budget checks plus runtime
  `EMFILE`/`ENFILE`/`ENOBUFS`/`ENOMEM`, refused-with-live-server, and
  server-stderr fd notes mark the cell `invalid`, never `fail`; only
  `fail` exits nonzero. Prove it without tuning the host:
  `python3 conn_scale.py --self-test`, or run any scenario under a
  lowered fd ceiling (`ulimit -n 512` covers the opener; the preflight
  check then marks ladder points invalid deterministically).
- **Accept (2)**: memory cells carry per-repeat
  `rss_baseline/loaded/delta_bytes` plus the median/min/max summary, and
  `--smoke` keeps 3 repeats with tiny ladders so CI exercises the gate.

## Statuses

`pass` | `invalid` (OS ceiling or server-side saturation: preflight
budget, errno, `<99%` established, `>1%` streams reset) |
`unsupported` (unresolvable TLS material) | `not_run`
(optional peer unrunnable) | `fail` (peer died, RSS unreadable,
handshake errors without an OS cause). Missing *required* peer binaries
fail the run before any cell, matching SB-11.

## Claim hosts

Use Linux with the server pinned to 1 CPU and record per-process/system file
descriptor limits. The 100k point requires more than larger fd limits: one
source address connecting to one destination address/port cannot supply
100,000 distinct TCP source ports. The current single-endpoint opener needs
a multi-address or multi-endpoint topology extension before that point can be
qualified. Do not prescribe an impossible `ip_local_port_range` wider than
100,000, or count an OS-limit row as a server loss.

Non-Linux / unpinned runs record that in `pinning` and stay diagnostic.
`grpc-bench-echo.json` is loaded directly by `run.py --scenario PATH`.
`--cells ID,ID` preserves the selected cells' order within every frozen repeat;
`--scenario-smoke` shortens durations but retains all repeats and the seed.
The report records frozen/effective parameters, source SHA-256, actual order,
and separate repeat logs. `--claim` blocks before launching endpoints because
this runner currently uses loopback and lacks verified runtime peer settings.
`--verify-fairness REPORT --claim` rejects configured/scripted settings,
missing repeats, resource windows, or headroom evidence.

## SB-19 extended cells

Adds the contract-section-3 axes the SB-11 harness does not cover:
client-streaming and pipelined-bidi shapes, gzip on/off, emulated 1 ms
and 10 ms RTT profiles, and overload/recovery cells. Runner:
[`extended_cells.py`](extended_cells.py), invoked via
`scripts/stack-matrix.sh --scenario <name>`. Server cells only: every
cell pins one server peer under test behind the fixed native open-loop
Poisson generator, reusing the SB-11 spawn/pin/preflight machinery.

## Scenarios

| File | Kind | Scoreboard | Cells |
|---|---|---|---|
| `extended-shapes.json` | fixed-rate new shapes | C3, D3 | client_stream 1 KiB x 2000 (runs); bidi_pipelined empty x 256 (frozen, unsupported) |
| `extended-gzip.json` | gzip on/off pairs | E4 | unary + server_stream 64 KiB x identity/gzip; native and tonic codecs runnable, official-peer gzip unsupported |
| `extended-rtt.json` | RTT holdouts | E5 | unary/client_stream/server_stream x 1 ms + 10 ms, verify-then-measure per repeat |
| `extended-overload.json` | 2x saturation + recovery | D7 | unary 1 KiB: saturation search, overload phase, recovery probes |

Cell order is frozen: peers in file order x cells in file order. Every
scenario keeps `repeats: 3`; the runner refuses fewer (accept-style
gate, mirroring SB-12). These are validation-stage cells: pass means
the cell ran and every offered call reconciles, never a leadership
gate; claim-grade statistics (5+ paired runs, contract section 6) are
SB-22's job, which re-freezes rates after a pilot.

### Check scheduling lag before comparing timings

A `pass` means the workload ran and its counts reconciled. Check
`schedule_lag` on the same cell in `report.json` before using its timings.
The terminal prints the same counts on the `[SB-19]` line. Each count
represents **measured probes**. A probe can include many RPCs.

| Probe status | What it means | How to use the result |
| --- | --- | --- |
| `within_limit` | Median scheduling lag is at most 10% of median end-to-end latency. Measured zero lag is valid. | Check CPU headroom, isolation, admissions and the workload budget separately. |
| `excessive` | The generator ran more than 10% late relative to median completion time. | Exclude this timing from endpoint comparisons. |
| `unverified` | Lag or completion p50 is missing or invalid, or completion p50 is zero. | Check the raw metrics. Missing samples are `null`. |

The [scheduling rule](../../../docs/benchmark-contract.md#41-coordinated-omission-prevention)
uses integer nanoseconds. A probe with 100,000 ns of lag and a 1,000,000 ns
completion p50 is within the limit. Another nanosecond of lag puts it over.

Open `schedule_lag.probes` to see why a timing was excluded. Each entry
covers one returned measurement, including discarded attempts and retries.
Warmup and RTT setup are separate. Find the raw RPC metrics in
`logs/<cell-id>-<tag>.json`.

| Check | What to read |
| --- | --- |
| Timing | `status` compares `lag_p50_nanos` with `p50_nanos`. Missing p99 also prevents a recovery verdict. |
| Generator CPU | `cpu_status` is `spare`, `saturated` or `unverified`. Read `cpu_note` when the quota or counters could not be verified. Both `saturated` and `unverified` block a comparison. |
| Admissions | Compare `offered_rate` and `max_in_flight`, then compare `admission` across peers. Look for the same offered, dispatched and successful counts with zero queue overflows. Missing counts are `null`. |

All 27 calls in a smoke test can succeed while `cpu_status` stays
`unverified`. On Linux with process descriptors the runner reads the final
counters before reaping the client. Even with a complete `cpu_counter_window`,
headroom requires at least two stable live observations of quota and affinity.
The legacy `cpu_saturated` flag blocks both missing evidence and measured
saturation. Treat older reports without these checks as unverified.

A nonzero `load` exit fails the cell even if it wrote a metrics file.
Check the logs for that attempt. Only returned measurements appear in
`schedule_lag.counts`. The separate `--stage` runner records CPU and lag
under `probe_resources[].saturation`.

Run these checks from the repository root. The self-test uses scripted
probes and a local ping listener. The second command replays the
[archived RPC metrics](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-ready-admission/README.md#next-check-for-the-matrix)
with the CPU flag held clear. It shows why the two checks matter. Of
72 reports, 29 exceeded the lag limit without triggering the rejection
check. Neither command requires a benchmark build.

```sh
python3 -B bench/stack-matrix/scenarios/extended_cells.py --self-test
python3 -B - <<'PY'
from collections import Counter
import gzip, json, sys
sys.path.insert(0, "bench/stack-matrix/scenarios")
import extended_cells as runner
with gzip.open("docs/evidence/grpc-driver-wakes/cells.json.gz") as f:
    cells = json.load(f)["cells"]
steps = [runner.step_from_metrics(c["job"]["rate"], c["metrics"]) for c in cells
         if "control" not in c["job"] and not c["job"].get("gap_ms")]
print(Counter((s["schedule_lag_status"], runner.generator_cap(s)) for s in steps))
PY
```

## Method in one paragraph

Each cell starts a fresh server with the SB-11 command and CPU pinning.
Fixed-rate cells discard one warmup and measure three repeats. RTT cells
check the configured delay with an empty unary ping through the same
proxy before warmup and each repeat. A failed ping check invalidates the
cell. Overload cells increase the offered rate until the server stops
keeping up. The scripted search retries rejections once with a higher
`--max-in-flight` cap. A live `load` exits on rejection, so the cell fails
before that retry. Missing CPU evidence or saturation also stops the
search. With a verified saturation rate, the protocol measures a baseline,
twice that rate and recovery at the baseline rate. Results include
goodput, error, timeout and rejection rates, p99 and time to recover.

## Frozen-but-unrunnable cells

`load --compression=identity|gzip` and `load-server` support all four
RPC shapes for native and both tonic codecs. Gzip requires gzip response
metadata on every call; a peer silently returning identity fails validation.
`transport_smoke.py` covers all nine plaintext directions and native TLS,
and captures plaintext gRPC message compression flags in both directions.
Both tonic codecs support TLS with the same Graviola provider,
explicit CA/name verification and the TLS 1.3 AES-128-GCM suite.
Pipelined bidi and configured official-peer gzip responses remain
unsupported and block any claim covering those cells.

## Accept evidence

- **Accept (1)**: every report reconciles offered vs
  successful/failed/rejected per probe; overload summaries carry
  `median_overload_goodput_mib_s`, `median_overload_rejection_rate`
  (+ error/timeout rates) and `median_recovery_time_s` with
  `recovered_repeats`. Prove it without claim hosts:
  `python3 extended_cells.py --self-test`, or run any scenario smoke
  (`--smoke --server-peers native`, >=3 repeats, tiny durations).
- **Accept (2)**: every RTT repeat embeds its `rtt_verify` record
  (configured ms, mechanism, baseline TCP ping, measured ping p50,
  verdict); unverified repeats are `invalid`, and the report carries
  `rtt_authoritative: false` with the claim note that authoritative
  RTT needs separate hosts plus tc netem.

## Statuses

A `pass` confirms workload validation. An `invalid` cell missed a
precondition such as RTT verification, accounting, CPU headroom or a
reproducible saturation point. `unsupported` covers pipelined bidi and
configured gzip responses on official peers. `not_run` means an optional
peer was unavailable. A `fail` indicates a failed probe or peer.
Missing required binaries stop the run before the first cell.

## Claim hosts

Linux, pinned CPUs; loopback-proxy RTT stays bench-only emulation
everywhere (authoritative RTT needs separate hosts, contract 3.6/8).
These scenarios use the [default zero-filled payload](../../../rpc-bench/src/payload.rs).
It compresses very well. Include the payload pattern when reporting gzip results.
