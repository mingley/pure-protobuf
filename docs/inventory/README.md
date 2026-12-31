# Archived experiments

This page lists early experiments that were closed. Check it before you retry an
idea. It does not describe today's code or performance. For that, see the
[evidence index](../evidence/README.md) and the
[current benchmarks](../benchmarks/README.md).

`#34` landed, `#27` was superseded by `#42`, and the other drafts were closed.
Later work can adopt a related technique with new evidence. In particular,
current `src/lazy.rs` does copy qualifying medium strings into owned storage;
that does not turn the discarded `#57` result into a measured win.

Cursor drafts [#27](https://github.com/mingley/pure-protobuf/pull/27),
[#32](https://github.com/mingley/pure-protobuf/pull/32),
[#36](https://github.com/mingley/pure-protobuf/pull/36),
[#39](https://github.com/mingley/pure-protobuf/pull/39),
[#41](https://github.com/mingley/pure-protobuf/pull/41), and
[#57](https://github.com/mingley/pure-protobuf/pull/57) were closed so they
would not sit stale. Longer records: [linking Google's output](rust-out-link.md),
[hello parse gap](parse-hello-gap.md), [hello parse difference](parse-hello-delta.md)
and [4 KiB parse](parse-4kib-delta.md).
Run the three probes from [one standalone crate](../../bench/probes/Cargo.toml).

| Source | Finding | Reproduce |
|---|---|---|
| #27 | Official rust_out vs pbrs was 234 rustc errors (`__internal::runtime` missing). Superseded by #42. | `cd rust_out_person && cargo test --offline` |
| #32 | Hello Parse ~23 ns vs prost; leftover is a **fixed per-message cost**, not bytes. Parent `Arc` was on the path then. | `cd bench/probes && cargo run --locked --release --bin parse-hello-gap` |
| #34 (landed) | Short strings (`len ≤ 23`) skip `Wire::ensure`. Hello Parse leftover shrank; 4 KiB did not. | None |
| #36 | After #34, leftover is `merge_inner` wrapper (Default 48 B vs 24 B, `CachedSize::dirty`). Do not sum isolated proxies. Do not mix hosts with #31. | `cd bench/probes && cargo run --locked --release --bin parse-hello-delta` |
| #39 | Flatten `merge_from_bytes` → `merge_inner` made hello Parse worse (~24.5 → ~32 ns). Do not retry that flatten. | [Flatten record](flatten-merge-inner.md) |
| #41 | 4 KiB still `Wire::ensure`s the 4099-byte parent frame. Leftover ~21–23 ns vs prost (reconstruct already slower than prost). | `cd bench/probes && cargo run --locked --release --bin parse-4kib-delta` |
| #57 | Draft heap-copy try (almost-whole `24..=256` into `ProtoString`). Closed without a demonstrated win; same-host combined encode/parse still lost. Later related implementations need their own evidence. | [Heap copy record](name80-heap-copy.md) |

The historical comparison used **#31: 52.2 vs 25.8 ns** for hello combined.
Keep measurements from different hosts and revisions separate; this archive
does not set the current scoreboard baseline.

The probes need Rust 1.88 or later and `protoc`. They use the same timer as
`tonic-bench`: the median of 15 runs of 40,000 iterations, in release mode with
thin LTO. CI and `cargo test --workspace` do not run them.
