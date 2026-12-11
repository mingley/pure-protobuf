# Four-reply gRPC server throughput at the same offered load

> **Historical timing.** The successful/s column counts drained calls but stops the clock after scheduling. Admission and latency use separate counts and timestamps. Rerun with [the corrected clock and client comparison](../grpc-client-four-reply-20261211/README.md#why-older-rates-need-a-rerun) before comparing rates across revisions. The archived inputs and their replay remain unchanged.

At 16,000 offered RPC/s, the native server served **99.56% and 99.73%** of offers within the 5 ms completion-p99 budget. Tonic served **98.29% and 97.49%** and missed the 99% admission floor in both blocks. At 32,000/s both servers missed admission. Native also missed the budget in one of the two 8,000/s blocks, so these short runs do not establish a sustained capacity threshold or a production speedup. They measure a fixed native client and the stock server binaries identified below. The earlier 0.80× native/Tonic result used an eight-in-flight closed loop. [Historical closed-loop comparison](../grpc-matched-endpoints-20261203/README.md) · [Same-CPU dispatch control](../grpc-stream-future-copies-20261207/README.md)

## Budget and admitted throughput

Each block offered 4,096 calls at each constant rate. The client used one warmed direct TCP connection on CPU 1. Both servers ran on CPU 4 with the same Prost schema, identity compression, two Tokio workers and application response channel depth eight. Each RPC carried a 1,024-byte request and four 1,024-byte replies, checked in full against deterministic noise. Both endpoints used two Tokio workers. Admission was capped at 32 concurrent RPCs. The preselected screen required at least 99% of offers served, zero gRPC failures or timeouts, and p99 completion within 5 ms of intended arrival. A refused offer remains in the denominator.

The two entries in each cell follow block order. The second block reversed both the rate sweep and the transport order at each rate. Throughput uses successful calls per measured elapsed second. First-reply and completion distributions use admitted calls. All admitted RPCs completed successfully. All missing offers were rejected by the load generator's concurrency limit.

| Offered/s | Server | Served of 4,096 | Successful/s | First p50, ms | First p99, ms | Completion p50, ms | Completion p99, ms |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | Native | 4,078 / 4,096 | 1,991 / 2,000 | .879 / .787 | 2.252 / 1.897 | .883 / .790 | 2.273 / 1.899 |
| | Tonic | 4,096 / 4,096 | 2,000 / 1,999 | .869 / .781 | 2.030 / 1.808 | .871 / .784 | 2.039 / 1.811 |
| 8,000 | Native | 4,041 / 4,096 | 7,887 / 7,983 | 1.003 / .985 | 5.182 / 2.202 | 1.006 / .987 | 5.184 / 2.203 |
| | Tonic | 4,096 / 4,096 | 8,002 / 7,984 | .954 / .971 | 1.813 / 1.912 | .956 / .975 | 1.818 / 1.914 |
| 16,000 | Native | 4,078 / 4,085 | 15,917 / 15,865 | 1.172 / 1.110 | 2.411 / 2.180 | 1.173 / 1.114 | 2.412 / 2.181 |
| | Tonic | 4,026 / 3,993 | 15,714 / 15,578 | 1.302 / 1.406 | 2.579 / 3.030 | 1.308 / 1.414 | 2.601 / 3.034 |
| 32,000 | Native | 2,687 / 2,731 | 20,754 / 21,145 | 1.503 / 1.495 | 2.145 / 2.118 | 1.505 / 1.498 | 2.146 / 2.119 |
| | Tonic | 2,376 / 2,422 | 18,550 / 18,630 | 1.673 / 1.700 | 3.668 / 2.413 | 1.688 / 1.705 | 3.670 / 2.418 |

The native 8,000/s miss included 55 local rejections, 2.582 ms p99 scheduling lag and 3.045 ms p99 post-dispatch service time. Its other block had zero rejections, 1.670 ms scheduling lag and .932 ms service p99. These percentiles describe different distributions. A useful next measurement is the distribution of actual inter-arrival times and occupied permits around local rejections on a second machine. The current data do not isolate a production writer change.

A separate delivery control offered 128 calls per server at 200/s with an application pause of 10 ms between responses. All succeeded. Native's first p50/p99 were .796/1.280 ms and completion p50/p99 were 33.967/35.488 ms. Tonic's were 1.553/2.804 ms and 34.702/37.050 ms. The pauses are part of full-stream latency and the 5 ms burst budget does not apply to this control.

## Active process CPU and server allocations

Timing above used uninstrumented binaries. In separate CPU runs, a client-side receiver identified the connected local TCP port and incrementally parsed HTTP/2 frame headers over fragmented reads. At receipt of the last of 32 warmup response trailers (eight for the delivery control), it sampled the kernel process CPU clocks of the live server and client. It sampled again every 128 measured trailers and at the exact final trailer when all offers were served. The denominator is the number of measured responses between the first and last such samples. Each run verified that observed terminal HEADERS equaled warmups plus the client's successful RPC count. Runs ending between checkpoints omit at most 127 successful responses from the CPU window.

Both process clocks include all threads, user and system CPU, measured over the same receipt-to-receipt interval. They exclude connection setup and idle wait before load generation. Under concurrency, work on adjacent calls can overlap the boundaries. The client clock includes the diagnostic receive hook and the CPU spent scheduling offers that were subsequently refused. CPU runs and timing runs use distinct processes and can admit different numbers of calls. See the raw checkpoints for complete denominators.

| Offered/s | Native client CPU, µs/completion | Native server CPU | Fixed client against Tonic | Tonic server CPU |
| ---: | ---: | ---: | ---: | ---: |
| 2,000 | 67.69 / 59.21 | 40.85 / 32.27 | 67.05 / 54.64 | 51.15 / 42.55 |
| 8,000 | 31.24 / 29.69 | 24.69 / 20.63 | 30.96 / 37.73 | 27.90 / 30.53 |
| 16,000 | 30.27 / 28.48 | 25.99 / 23.18 | 34.82 / 24.40 | 30.95 / 23.27 |
| 32,000 | 25.43 / 23.57 | 17.87 / 18.40 | 24.54 / 25.08 | 22.72 / 21.87 |

Two further 8,000/s runs attached a small glibc allocation counter only to the server. Between the same wire boundaries it observed **17.96 entries / 23,548 requested bytes** per covered native completion (1,536 covered of 1,613 admitted) and **42.29 / 30,497 bytes** for Tonic (1,920 of 2,041). Those runs made 2,048 offers each and rejected 435 and seven respectively. Counts are successful dynamically routed malloc, calloc and realloc requests, including the full new size of realloc. Aligned or internal libc calls that bypass those symbols are outside this count. The paired relaxed atomic totals can change slightly while a concurrent snapshot is read.

Timing admitted 59,349 of 65,792 offers, the CPU runs admitted 58,392 of 65,792, and the allocation runs admitted 3,654 of 4,096. Each observed timeout and gRPC-status failure count was zero. All 38 runs showed zero new cgroup throttle periods. The container's quota was four CPU-seconds per second over CPUs 0–4. CPU 1 and CPU 4 had distinct core IDs on package 0 and each reported a singleton sibling list. Both recorded five host steal ticks across the timing cells. Other host users and scheduling were uncontrolled. This is one shared Linux x86-64 host.

## Binaries and replay

Both server routes came from the same shipping release-profile executable, SHA-256 `358c388389cc33c699ae4cb6b34039b1e17f580c9f7d6107dd97c7ffe1462a44`. Its native runtime base is `e756bdd1db8279024507901708d4dd288c5f18c7` with the rpc-bench files from `f35976d20d1458a6b61b4c56af8bd28d0c1bc52f`. The fixed native client SHA-256 is `482c0d5b73441f492f48f4beb2af59de90216a0b03315eccb9a2d61d0ac93d0e`, from `ed631498399144cceff581e0c3112f9faa493771` with rpc-bench files from `63fec0e4d43df1549a0bf8e8ba79051059156aa5`. The client harness was built at opt-level 1 against release-profile dependencies. The source under review was `73738704d093cc9b01f2a3f277b5131d73bfeeab`; it was not relinked for this gate. [Frozen server build](../grpc-response-channel-depth-20261207/README.md) · [Frozen client build](../grpc-load-warmup-20261207/README.md)

Run `python3 -B report.py` in this directory to verify the captures and print the latency, CPU and allocation rows. Use `--results DIR` to check copies. The report checks the order and workload of every cell against the capture schedule before computing the two-block verdict. Previously, replacing the losing native 8,000/s block with a second copy of the passing block produced a false pass. Run `python3 -B test_report.py` to check the archived verdict and rejection of duplicate and missing blocks.

The gzip JSON files retain load-generator output, both endpoint identities, clock checkpoints, latency histograms, local rejections, cgroup deltas and CPU tick deltas. To repeat in a separate directory on glibc Linux with CPUs 1 and 4, set `PACKET`, `SERVER` and `CLIENT` to absolute paths.

```sh
cc -Wall -Wextra -Werror -O2 -fPIC -shared "$PACKET/wire_cpu.c" -o wire_cpu.so
cc -Wall -Wextra -Werror -O2 -fPIC -shared "$PACKET/allocation_count.c" -o allocation_count.so
for mode in timing cpu alloc; do
  python3 "$PACKET/screen.py" --server "$SERVER" --client "$CLIENT" \
    --hooks "$PWD" --mode "$mode" --out "$mode.json.gz"
done
```
