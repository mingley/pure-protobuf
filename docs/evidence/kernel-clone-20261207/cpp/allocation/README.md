# C++ allocation requests during an arena deep copy

The counter runs the C++ peer's existing `copies` loop in a separate executable. It measures one thread's successful global scalar and array `operator new` calls, the requested bytes, and non-null `operator delete` calls, including aligned, sized-delete and nothrow forms. Verification, creating the source, warmup, output and teardown of the source are outside the measurement. Each destination arena is constructed and destroyed inside it. The hook delegates storage to `malloc` or `posix_memalign`; direct C allocator calls, allocator bookkeeping, RSS and other threads are outside its scope. [Counter](meter.cc) · [Changes to the timing peer](counts.patch)

Empty, scalar and four-node messages used 1 allocation request, 256 bytes and 1 free per operation. Both 1,024-byte string cases used 3 requests, 1,521 bytes and 3 frees. For every case the 512-operation totals were exactly twice the 256-operation totals. [Raw counts](counts.csv)

The executable exports the replacement operators to the pinned shared libraries. `--meter-verify` checks a 73-byte, 64-byte-aligned nothrow array allocation and release, then makes a 65,536-byte `Arena::AllocateAligned` request on a fresh default arena. This produced 1 allocation request of 65,552 bytes and 1 free. After counting stopped, `dladdr` resolved the return address of that allocation to the pinned `libprotobuf.so.35.1.0`. Both controls and the five external protoc wire fixtures passed, including rejection of an intentionally wrong fixture.

## Replay

Use the C++ peer source and pinned toolchain work directory from the parent screen. The captured C++ source SHA-256 was `7b4403ae81917c1a0441919fb607e6fb235373caee2816c85d81907f1ba72d53`, generated schema object `01d4582f83d4800e6f2d5346df28e4035f42601db6a70e3a4cee84a339ed90af` and libprotobuf `b1447a7be876b66bdaa16dc9273dd5f0b3466d458f9148f7b90a1746c74c5c09`. At the original toolchain path, the instrumented executable's SHA-256 was `9ece4845d7c50fd1e55aaaedfb505b301bc4b490b233ff5107421ae4ef25b51a`. The executable embeds the absolute sysroot library path.

```sh
bash build.sh ../copy.cc "$pinned_work" "$out"
python3 counts.py "$out/copy-cpp"
```
