# Fresh scalar-message allocations and a rejected presence-buffer cache

Each strict parse, six typed reads and drop on the 23-byte Google-generated Rust fixture requested four allocations at `ef55ff1`. An address-recording allocator matched the field Vec buffers and message node to the live public raw message. Constructing an arena by itself identified its 112-byte request. Allocation order was **112 B for the arena, 96 B for six field values, 6 B for six booleans and 96 B for the message node**. Both vectors are independently observable, mutable and owned. Making them overlap would violate their independent deallocation contracts. [Address classification](stock-order.csv) · [Allocator probe](allocations.rs)

The experiment saved one detached, cleared presence Vec per thread, capped at 64 bytes and reused only for an exact capacity match. The first six-field parse on a new thread used four requests and retained six bytes on drop. The second and third used three requests totaling 304 bytes. Empty messages and wider tables bypassed the cache. Tests checked exact capacity, disjoint simultaneously live owners, resets, sending an owned message across threads, strict versus partial parsing of absent required fields, clone/merge/clear and unknown-field round trips. [Experimental patch](candidate.patch.gz) · [Cold allocation trace](candidate-order.csv)

| Public call | Warm paired stock / candidate CPU, first / repeat | Requests and requested bytes, stock → candidate |
| --- | ---: | ---: |
| Six known fields, six getters | 1.020× / 1.016× | 4 / 310 → 3 / 304 |
| Empty | 0.948× / 0.929× | 2 / 208 in both |
| Required two-field message | 1.028× / 1.016× | 4 / 242 → 3 / 240 |
| Sparse table, field 4095 | 1.020× / 1.048× | 4 / 259 → 3 / 256 |
| Wide table, replacement oneof and repeated field | 1.020× / 0.996× | 7 / 1532 in both |
| One string map entry | 1.001× / 1.011× | 13 / 713 → 12 / 712 |
| Alternating six-field and two-field messages (pair) | 0.952× / 0.939× | 8 / 552 in both |
| Four simultaneously live six-field messages (group) | 1.009× / 0.998× | 16 / 1240 → 15 / 1234 |

Hold this cache out of production. On the repeat, Rust used 167.10 ns stock and 164.28 ns with the cache, against 93.06 ns for direct C/upb 35.1. Empty and mixed-schema calls both lost CPU across the two runs. All calls ran on CPU 2 of one shared AMD EPYC 9V74 host, using ordinary optimized Cargo builds of the std-enabled Google-binding kernel with native-generator features disabled. Each of 12 blocks used fresh processes with 1,024 warm-ups and 96,000 timed calls. The repeat reversed arm order. Allocation probes used separate executables and 256 or 512 calls. Both captures recorded zero additional cgroup throttles. Rust allocation counts exclude TLS bookkeeping outside `GlobalAlloc`. [Build inputs](builds.json) · [Timing samples](cpu.csv.gz) · [Allocation samples](alloc.csv.gz)

Run `sha256sum -c SHA256SUMS` and `python3 summary.py` here to check the packet without rebuilding. The following replays the source comparison with Rust 1.100.0, protoc 35.1, cached Cargo dependencies and the pinned Google C archive. Substitute an allowed CPU for 2.

~~~sh
python3 replay.py --repo /path/to/pure-protobuf --work /tmp/presence-reuse \
  --upb-headers /path/to/protobuf-4.35.1-release/libupb --upb-archive /path/to/liblibupb.a
python3 capture.py /tmp/presence-reuse 2 0
python3 capture.py /tmp/presence-reuse 2 1
~~~
