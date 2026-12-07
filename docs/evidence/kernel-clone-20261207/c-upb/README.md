# Direct C/upb deep-clone control

The source message and MiniTable remain live across the loop. Each operation creates an independent destination arena, calls `upb_Message_DeepClone` and releases the destination arena. Five cases cover an empty message, the six-scalar 23-byte fixture, one 1,024-byte string, the same final string after eight setter calls, and a recursive four-node message containing the values 1 through 4. Each setter call stores a separate arena-owned buffer. Source construction, verification and source teardown are outside the measured interval. [C peer](peer.c)

The uninstrumented executable prints integer process CPU nanoseconds followed by monotonic wall nanoseconds. It warms up with N/8 operations. The separately compiled allocation executable omits warmup and timing. It counts positive-size calls, requested bytes and free calls at the official global upb allocator, using the same repository meter as the direct C lifecycle screen. Each count at N=512 exactly doubled the N=256 observation. The empty, scalar and node cases used 1 allocation request/360 bytes/1 free per clone. Both string cases used 2 requests/1,400 bytes/2 frees. These are C global allocator requests, including arena overhead. [Raw batch totals](counts.csv)

Both binaries passed `verify`. It checks exact serialized bytes before and after cloning, unique root and nested message pointers, and distinct source/clone string storage. It changes the scalar source, overwrites the original string bytes, or mutates the deepest original node, releases the source arena, and checks that the clone still serializes to the original fixture. The empty copy has a distinct root and encodes to zero bytes after its source is gone.

## Replay

Use a checkout containing the original checked Google-generated bindings, the two fixtures for this experiment, and the [previously identified release C archive](../../kernel-upb-lifecycle-20261207/README.md). The build extracts the upb and UTF-8 headers from the `protobuf 4.35.1-release` crate after verifying its SHA-256 against `tonic-bench/Cargo.lock`. It reads mini descriptors directly from the checked bindings, links the recursive Node MiniTable, and verifies both fixture digests. The C compiler was Debian GCC 14.2.0-19 with `-std=c11 -O3 -DNDEBUG`, without LTO. The reused release archive and both of its C objects identify the same GCC version. [Build and input verification](build.sh) · [Descriptor extraction](inputs.py)

```sh
bash build.sh "$repo" "$fixtures" "$protobuf_crate" "$liblibupb_a" "$out"
"$out/peer" verify
"$out/peer" name8 1000
"$out/peer-meter" name8 256
"$out/peer-meter" name8 512
```

| Capture input | SHA-256 |
|---|---|
| Official protobuf SDK crate | `a169648cc34d6f327fea8919ca63f38261fb26405fde8879745dc0a483db328e` |
| Direct C release archive | `428ee54f9a4a8dc6e666143510747b9c8e11d6dca4c9d51c4543d670c526fd7d` |
| Generated `codec_cases.u.pb.rs` | `e46337aa57e11739e462f56fcedcf8f0553fb7a8933356a239893a7f2c0d35af` |
| Uninstrumented peer | `9e92d43d12e35b269fe15478d34193ca47b7249c2f911c9a29962a678eea759c` |
| Allocation peer | `6d07e1273644d359a4f753e26ad6f5eacffa67abc057083c8e10846d2290b288` |
