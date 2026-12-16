# Does one arena borrow speed up repeated byte strings?

**UK-07l · December 16, 2026 · held.** Moving the arena borrow out
of the repeated-value loop saved less than 1% of guest instructions
on nonempty runs. It added a few instructions to singletons and left
the two allocations per nonempty value in place.

| Parse and drop | [Before](base.txt) | [One borrow per run](fast.txt) |
| --- | ---: | ---: |
| 256 eight-byte values | 229,100.75 | 227,063.75 |
| 32 twelve-byte strings | 27,176.38 | 26,931.38 |
| One eight-byte value | 2,583.25 | 2,586.25 |
| One empty value | 2,013.75 | 2,021.75 |
| 1,024 empty values | 86,990.88 | 83,929.88 |
| 32 byte values and 32 strings | 55,118.75 | 54,628.75 |

Each count is one Callgrind 3.24.0 window divided by eight iterations.
Both arms passed all 37 wire checks with protoc 35.1 generated Rust.
The [experimental diff](borrow.patch) applies to
[`1018564`](https://github.com/mingley/pure-protobuf/commit/10185649e497f2b109dba410a88e9f3a23125645).
No wall timing, C run or production change came from this screen.
For the direct C comparison, see the [previous measurements](../README.md).

Run `bash docs/evidence/kernel-empty-bytes/borrow/screen.sh` from the
repository root on Linux with Rust 1.100.0, protoc 35.1, Valgrind and
the [probe dependencies](../../kernel-packed-decode/build.sh) cached.
The script prints its scratch directory and per-iteration counts.
The next useful experiment needs fewer allocations without retaining
unused header storage after combining many small children.
