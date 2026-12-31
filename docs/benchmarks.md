# Find a benchmark result

Pick your question and go straight to the numbers. For the short version with
charts, read [results at a glance](benchmarks/README.md).

Each table names its dated source, peer versions and raw captures. None of
them meets the stricter [rules for a qualified claim](benchmark-contract.md)
yet, because they come from shared machines.

## Messages

| Question | Answer |
| --- | --- |
| Is pbrs faster than Prost? | [Usually, except on some builds](benchmarks/README.md#pbrs-messages-vs-prost) |
| Which cases does Prost win? | [Every loss](benchmarks/protobuf.md#messages-strings-and-lists) |
| What does a Tonic service gain? | [Five kinds of call in one Tonic server](benchmarks/README.md#inside-a-tonic-server) |
| Are small messages still slow to build? | [Build, encode and drop apart](evidence/small-builds-20261231/) |
| How fast are packed integers? | [Fixed and shuffled values](benchmarks/protobuf.md#packed-integers) |
| How do pbrs messages compare with C upb? | [All 130 cases with C upb](evidence/native-nested-20261231/#every-case) |
| How much memory stays in use after parsing? | [Retained memory](evidence/native-nested-20261231/#retained-memory) |

## Google's generated Rust API

| Question | Answer |
| --- | --- |
| Is the pbrs kernel faster than C upb? | [Summary](benchmarks/README.md#google-kernel-vs-c-upb) and [full tables](benchmarks/google-kernel.md) |
| What does editing a parsed message cost? | [Edits of parsed messages](benchmarks/google-kernel.md#edits-of-parsed-messages) |
| What about many different messages, and memory? | [Different messages, replies and memory](evidence/kernel-newer-upb-20261231/) |
| Where does C upb still win, and why? | [Cause of each loss](evidence/kernel-peers-20261231/#what-c-upb-still-wins) |
| What if I both forward and change messages? | [Mixed use](evidence/kernel-mixed-20261231/) |

## gRPC

| Question | Answer |
| --- | --- |
| Is pbrs-grpc faster than Tonic? | [Nine workloads](benchmarks/README.md#pbrs-grpc-vs-tonic) |
| What if I change only the server or only the client? | [Server and Client columns](benchmarks/grpc.md#grpc-with-the-same-codec) |
| What if I also use pbrs messages? | [Native codec](benchmarks/grpc.md#native-codec-with-pbrs-grpc) |
| How long do calls wait at the stream limit? | [First replies](benchmarks/grpc.md#two-replies-from-a-fixed-tonic-server) and [the study](evidence/slot-order-20261231/) |
| Do more connections or workers help? | [Workers](benchmarks/grpc.md#client-workers) and [connections](benchmarks/grpc.md#connection-count) |
| How are large or long streams? | [Longer streams](benchmarks/grpc.md#longer-streams) |
| Why can short streams fail under overload? | [Queued DATA](evidence/server-readers-20261222/) |
| What is the latency at a fixed request rate? | [No valid ranking yet](benchmarks/grpc.md#scheduled-calls) |

## Everything else

| Question | Answer |
| --- | --- |
| How do I check or repeat a result? | [Run the benchmarks](benchmarks/running.md) |
| What did you try that did not work? | [Disabled experiments](benchmarks/experiments.md) |
| What needs more work? | [Performance gaps](gap-audit.md) |
| What are the targets? | [Performance targets](scoreboard.md) |
| Where is every study? | [Evidence index](evidence/README.md) |
| Where are the older results? | [Previous benchmarks](benchmarks-history.md) |

## Older direct links

<a id="protobuf-and-code-generation"></a>
<a id="when-does-a-packed-field-keep-the-input"></a>
- [Packed field ownership and code generation](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks.md#protobuf-and-code-generation)
<a id="latest-runtime-and-generator-results-october-27"></a>
<a id="typed-map-iteration-october-27"></a>
- [Earlier runtime and map experiments](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks.md#older-direct-links)
