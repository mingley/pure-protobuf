# Should I clear a list or replace it?

Use `batch.high_mut().clear()` if you expect to refill this list soon.
Use `batch.set_high([])` to release the list storage when you are done
with it. Both preserve the payload in `batch.extra`. [Try the two calls
on a bundled type](../../guides/codegen.md#reuse-or-release-a-list-of-messages).

With five small children followed by a 4 KiB payload, clearing kept
**49,488 bytes** in pbrs and **256 bytes** in Prost. Both could then
append and merge one child each without allocating. Replacing the list
returned all measured list storage in both libraries. The next append
requested 312 bytes in two calls in pbrs and 128 bytes in one call in
Prost. Neither merge allocated.

## How much storage did clearing keep?

These are live allocator layout bytes after parsing, appending a child,
merging another and clearing the populated field. A split like 5 + 10
places five children before the payload and ten after it.

| Children on the wire | Payload | pbrs | Prost |
| --- | ---: | ---: | ---: |
| 4 | 4 KiB | 1,032 | 256 |
| 5 | 4 KiB | 49,488 | 256 |
| 5 | 64 KiB | 786,768 | 256 |
| 5 + 10 | 4 KiB | 50,064 | 1,024 |
| 5 + 16 | 4 KiB | 50,424 | 1,024 |
| 5 + 16, fifth child spans 128 bytes | 4 KiB | 52,008 | 1,024 |
| 256 | None | 33,864 | 16,384 |

The refill costs above held across all seven inputs. In the 128-byte
case, clearing also released the fifth child's 124-byte string in both
libraries. Replacing the list cannot reduce the [initial allocation at
the fifth child](../repeated-child-limit-20261214/README.md).

## Check the measurements

Read the saved rows for five children and 4 KiB from the repository root.

```sh
study=docs/evidence/repeated-child-clear-20261214
gzip -dc "$study/results.csv.gz" | awk -F, 'NR == 1 || ($1 == 5 && $2 == 0 && $4 == 4096)'
```

The [single-threaded consumer](clear.rs.inc) compares generated pbrs at
`a1d114b599831af7d52c72cc8fd7ccbf6c557cc4` with Prost 0.14.4. Both
take a clone of the same shared input and use `Bytes` for the payload.
The caller keeps the input alive. Prost uses `high.clear()` or assigns
`Vec::new()`. Before and after each edit, the encoded message must
match a separately edited Prost reference. Validation runs outside the
counted operations.

`live` adds requested bytes and subtracts released bytes at each step.
A successful reallocation counts the full new layout and releases the
old layout. This explains why Prost requested 384 bytes to parse five
children and kept 256. Each drop must bring the balance to zero.
These counts exclude the shared input, allocator overhead and stack
space. They do not predict process RSS or elapsed time.

To rebuild, use a checkout containing the pinned commit, Bash, GNU sed,
Rust, `protoc` and the locked dependencies. The saved run used x86-64
Linux, glibc 2.41, rustc 1.100.0 and protoc 35.1. Layouts can vary by
platform or toolchain. The [build script](build.sh) creates a temporary
consumer and adds counters only there.

```bash
study="$PWD/docs/evidence/repeated-child-clear-20261214"
work=$(mktemp -d)
(
    set -eo pipefail
    cd "$work"
    bash "$study/build.sh"
    target/release/clear > results.csv
    gzip -dc "$study/results.csv.gz" | diff -u - results.csv
)
```
