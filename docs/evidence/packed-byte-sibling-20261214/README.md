# Which field keeps the input alive?

A shared message can hold a packed list of IDs and a `bytes` payload.
If you plan to keep the message, [check both fields](#what-stays-alive).
To choose a getter or detach a payload, see the [byte storage guide](../../guides/bytes.md).

**PK-04aq, local dev-loop evidence.** The [runtime change](https://github.com/mingley/pure-protobuf/commit/fb28fb3f227ad609a14b0543e69ad55f04afed1b)
validates the first packed run on its parent. When a small run must
detach, the parser skips creating and dropping a shared window.
The [base](https://github.com/mingley/pure-protobuf/commit/5fbd98ff32b66c64c3a52660b8d5416ecbb9f835)
made that window before deciding to copy. Updating the runtime
is enough for generated bindings that call `append_varint_run`.

Try these from the repository root. The first command compares CPU,
elapsed time, p50, p99 and allocation requests for one first read.
The next two show all losses and repeat the CPU comparison after
relinking. No compiler is needed to read the captures.

```sh
study=docs/evidence/packed-byte-sibling-20261214
python3 -B "$study/study.py" report shareoverread1
python3 -B "$study/study.py" report --all
python3 -B "$study/study.py" recheck
```

## What got faster?

We expected fewer instructions when a packed run must detach from a
shared input. In the [before profile](old/shareoverread1.svg) the
temporary window took 60 instructions out of 1,660 on a first read
of one ID. In the [after profile](new/shareoverread1.svg) the call
disappeared. The packed append went from 248 to 170 instructions.

Across 72 generated cases, **34 saved at least 2% in instructions**.
The largest increase was 0.61% on eight borrowed runs with two IDs
each. Generated allocation requests and bytes stayed unchanged.
We applied the [dev-loop limits](../../../bench/devloop/src/main.rs)
to [before](old/work.json.gz) and [after](new/work.json.gz)
Callgrind and allocation counts. Revert if a targeted improvement
falls below 2%, a case exceeds 1% more work in any of those measures,
or validation or input lifetime changes. Actual timings vary more.

**Two cases reached 3× Prost 0.14.4 on both clocks and both CPUs.**
Both took empty inputs. **63 trailed Prost** throughout. Neither count
changed. These are selected codec operations on one host. The message
is named RPC, but no transport, reflection or direct kernel timing
ran in this comparison.

Each pair below gives old CPU time divided by new CPU time, then the
matching Prost time divided by new pbrs time. Each column shows logical
CPUs 4 and 2. Larger than one favors the new pbrs build.

| Operation | Old / new | Prost / new |
| --- | --- | --- |
| 1,024-byte shared input, parse one ID | 1.006 / 1.020 | 0.660 / 0.666 |
| 1,025-byte shared input, parse one ID | 1.069 / 1.078 | 0.703 / 0.695 |
| Same input, parse and read | 1.048 / 1.078 | 0.554 / 0.560 |
| 4,095-byte payload, shared parse | 1.055 / 1.039 | 0.508 / 0.498 |
| 4,096-byte payload, shared parse | 1.123 / 1.113 | 0.827 / 0.806 |
| 64 KiB shared input, parse one ID | 1.124 / 1.116 | 0.819 / 0.823 |
| 1,025-byte shared input, parse 16 IDs | 1.075 / 1.080 | 1.300 / 1.306 |
| Same input, parse and read | 1.053 / 1.041 | 0.925 / 0.923 |
| All fields populated, shared parse and forward | 0.964 / 0.964 | 1.163 / 1.154 |

For `shareoverread1`, elapsed p50/p99 moved from 141/251 to
140/230 ns on CPU 4 and 140/260 to 140/240 ns on CPU 2. The empty
timer measured 20/50 and 20/40 ns. On `sharelargeparse1`, p99
went from 170 to 161 ns and from 170 to 171 ns.

**The full message got slower.** With shared input the populated
forwarding control took about 3–4% more CPU even after relinking.
Its p99 moved from 631 to 921 ns on CPU 4 and from 1,002 to 621 ns
on CPU 2. The borrowed forwarding slowdown mostly disappeared on
relink. Likewise the original borrowed split read took about 2%
more CPU, while the second binary’s results varied by CPU. Keep
these controls in the next comparison.

## What stays alive?

Suppose a handler caches a message with one numeric ID and a byte
payload. The header and ID together take six bytes in these examples.
Which field keeps the *original* input alive after `parse_bytes` consumes
the caller’s last handle?

| Logical input | Payload | Default fields | `Config::bytes` on the payload | Prost `Bytes` |
| ---: | ---: | --- | --- | --- |
| 1,024 | 1,018 | ID | ID and payload | Payload |
| 1,025 | 1,019 | Neither | Payload | Payload |
| 4,101 | 4,095 | Neither | Payload | Payload |
| 4,102 | 4,096 | Payload | Payload | Payload |

The two fields have different rules. At 1,024 bytes a one-byte packed
run can still use a shared window. At 1,025 bytes it detaches. A
default singular bytes field copies anything shorter than 4,096
bytes. An explicitly selected nonempty payload can retain the input
at every size. [Choose storage for your field](../../guides/bytes.md#should-i-select-this-field).

The [consumer](consumer.rs) parses an exact-size input and then a slice
from a 64 KiB owner. A weak observer checks whether the original backing
still has a strong reference. The [recorded lengths](owners.txt)
count the reachable input, excluding allocation overhead and other
storage. They do not measure process memory. In the default 1,024-byte
case, keeping the last unmodified clone can keep all 65,536 bytes
alive. Editing its IDs releases that backing. In the selected case
the payload still needs it. Clearing the payload releases the last
reference. The test also keeps a selected payload after dropping its
message, then detaches it with `into_vec()`.

For Prost we decoded the same input, edited the ID list and replaced
the bytes field. We verified the input stayed live until replacement.
The ID list is an owned `Vec<i32>`. All lifecycle assertions run outside
the timed loops.

## Which costs changed?

On a fresh, uniquely owned `Bytes` allocation, even a temporary
slice may require a new reference count. The [direct test](../../../tests/repeated_storage.rs)
calls `append_varint_run` at an offset of one in a 1,025-byte input.
For a single ID the base made two allocation requests. The new
path needs one for field storage. It validates before saving
anything and takes zero requests for the truncated varint. The
generated `parse_bytes` test uses an already shared handle on
both sides. Its savings come from less work per call.

At 4,095 bytes, the default parse requested 4,423 bytes and the
selected parse requested 312. Only the default released the
input. At 4,096, both kept it and requested 328 and 312 bytes
respectively. The layout of the group containing the selected field
also differs. The change between those configurations includes more
than the payload copy. Run `report selectedsharebelowparse1` and
`report sharebelowparse1` to compare them against Prost `Bytes`.

The [first experiment](first.patch) checked whether the field
would detach in front of the existing call to `append_wire`. It
reduced instructions on the target but left a second policy check
on retained windows. [Thirteen controls](first.json.gz) exceeded
the 1% work limit, including a 2.55% increase on `splitread16`.
The accepted version puts the decision in the first-run path and
shares the field initializer with both append methods. Adding
`#[inline]` to `append_varint_run` also failed to remedy the
forwarding loss. GNU objcopy produced [identical .text hashes](code.sha256)
with and without that hint for both timing builds. We omitted it.

To inspect the rejected variant, keep the current code untouched.
Run the work comparison with its archived capture. The guard should
report the 13 regressions and exit unsuccessfully.

```sh
study=docs/evidence/packed-byte-sibling-20261214
failed=$(mktemp -d)
mkdir "$failed/old" "$failed/new"
cp "$study/old/work.json.gz" "$failed/old/"
cp "$study/first.json.gz" "$failed/new/work.json.gz"
python3 -B "$study/study.py" report --results "$failed" --work
```

## Reproduce the measurements

From a checkout with full history, use Linux, GNU sed, Rust 1.100.0,
protoc 35.1, Valgrind 3.24 and Python 3.12. Pick two allowed logical
CPUs. This run used CPUs 4 and 2 on one AMD EPYC 9V74 host.

```sh
set -eu
study="$PWD/docs/evidence/packed-byte-sibling-20261214"
out=$(mktemp -d)
(
    cd "$out"
    bash "$study/build.sh" old
    (cd old && bash "$study/profile.sh")
    bash "$study/build.sh" new fb28fb3f227ad609a14b0543e69ad55f04afed1b
    (cd new && bash "$study/profile.sh")
    ./new/field.time live | diff -u "$study/owners.txt" -
    python3 -B "$study/study.py" report --results . --work
    python3 -B "$study/study.py" collect --cpus 4 2
    python3 -B "$study/study.py" report --results . shareoverread1
    python3 -B "$study/study.py" recheck --cpus 4 2
)
```

The [builder](build.sh) generates two wire-equivalent versions of
[the RPC fixture](../../../proto/codec_cases.proto) with `int32` IDs
at field 6 and the payload at field 9. Prost uses `Bytes` for both.
Only `Selected` uses `Config::bytes` in pbrs. The archive, Cargo.lock,
compiler and consumer are fixed. The second build replaces only
`src/packed.rs`. Each revision builds the same timing consumer under
two binary names and a separate allocation counter.

The [case list](study.py) reuses [the paired harness](../packed-field-group-20261214/README.md#reproduce-the-measurements).
A `selected` prefix chooses the configured field. `share` passes an
already shared `Bytes` clone to both parsers. Otherwise both take a
borrowed slice. `edge` and `over` fix the frame at 1,024 and 1,025 bytes.
`below` and `at` fix just the payload at 4,095 and 4,096. `large` makes
a 64 KiB frame. The suffix counts IDs. `read` includes the parse,
first sum of IDs and drop. `cached` measures the next sum on an
existing message. `cycle` reads the IDs, clones the message, drops
the original and reads the copy. `readedit` reads, appends an ID and
serializes. `forward` serializes without requesting the IDs. The
untimed checks compare sums and serialized bytes before and after
mutation, including an unchanged clone.

Each [first](paired.json.gz) and [longer](long.json.gz) capture uses
16 alternating randomized blocks, process CPU time and elapsed time.
The second CPU uses four times the batch size. Each latency percentile
uses 1,024 separate observations, nearest rank, with timer overhead.
Use the faster linked Prost control in each block. The
[recheck](recheck.json.gz) repeats batches on both CPUs for ten blocks
per CPU with the original and independently linked binaries.

## Check correctness

From the root, use the [pinned tools](../../../vendor/google/PIN)
and run these checks. The [nested window test](../../../src/packed/wire_tests.rs)
compares the direct and generated append paths around the frame,
quarter-frame and payload thresholds. The allocation test includes
a non-minimal varint and a truncated one.

```sh
cargo test --locked -p pbrs --test repeated_storage detached_varint_run
cargo test --locked -p pbrs --lib lazy_packed_runs_apply_the_root_frame_sharing_policy
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime --test differential_binary --test google_shared
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo deny --offline --locked --workspace check
bash scripts/regen-generated.sh --check
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
RUSTDOCFLAGS="-D warnings" cargo doc --locked -p pbrs --no-deps
cargo test --locked -p pbrs --test codegen_compat
cargo test --locked -p pbrs --test documentation
python3 -B scripts/plan-lint.py
```

On `fb28fb3` all 13 bundled bindings matched. [Google conformance](conformance.json)
passed 5,631 binary and JSON cases and 909 text cases in each of three
runs through Edition 2023, with no failures or skips. Edition 2024,
Miri, fuzzing and release qualification remain outside this study.

Both input APIs matched the [upb 7.35.1 comparison](../packed-field-group-20261214/README.md#verify-correctness)
on all 67,072 padded inputs, including 33,536 malformed payloads.
The protoc 35.1 C++ command line agreed on 151 boundary examples.
The Rust shared test runner passed 248 tests in 19 upstream suites
and one local suite, with seven documented exclusions.

The 386 focused tests passed on stable Rust and 337 on Rust 1.85.
All 19 no-default-feature storage tests and 13 code generation
compatibility tests passed, including the isolated offline consumer.
We also ran the [byte storage example](../../guides/bytes.md) with the
locally verified [0.2.4 archive](../release-candidate-065dea4.json)
and the candidate runtime in an offline binary crate. Cargo used
path overrides for each source. These are automated consumer checks.
Hands-on feedback from readers is still needed.

## Next experiment

Start with `sharefullforward16`. Hold the full message and ownership
fixed. Compare parse and drop, the first write including parse and
a write on a prepared message. Repeat with only the packed list
absent. Keep the same types, populate the map with one key, verify
the written bytes and alternate the binary order on two builds.
The [paired controls](recheck.json.gz) implicate a real cost on the
shared path. The profiles here cover the detached read and cannot
explain that slowdown.

Then compare `shareoverparse16` with `shareoverread16`. Add a
cached sum and a decode-only control to separate building the
vector from iterating over it. The first read includes allocation,
validation and drop. Avoid treating the difference in ratios as a
measurement of the getter in isolation.
