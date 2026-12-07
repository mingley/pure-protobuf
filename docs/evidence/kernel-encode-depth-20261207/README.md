# Encoding depth for official Rust-generated messages

The pinned Google C/upb encoder starts with a budget of 100. A present message or group must leave a positive budget after descent, so the deepest encodable child is 99 edges below the root. A present empty child counts. An absent child and an empty repeated field or map add no child edges. Repeated siblings each use their parent's remaining depth independently. A map's synthetic entry does not consume an encoder level; a message value within it does. Groups preserved as unknown wire data are forwarded by the encoder. The parser has separate checks for wire nesting, including map entries and unknown groups. [Google encoder](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/wire/encode.c) · [Default limit](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/wire/internal/constants.h).

| Comparison | Baseline | Candidate |
| --- | ---: | ---: |
| Public parse/build and encode outcome, including successful output length, matching Google | 92/126 | 126/126 |
| Previously identified 99-layer implicit-child map encodes rejected like Google | 0/2 | 2/2 |

The probe generates the original Rust bindings for `depth.proto` using protoc 35.1. It tests parsed wire and constructed messages at 0, 97, 98, 99, 100, and 101 enclosing layers. It includes singular and repeated messages, singular and repeated groups, scalar and message-valued maps, empty and allocated-empty collections, absent and explicitly empty children, and opaque bytes. The direct Google C peer checks the actual maximum-depth encoder status. Both Google implementations agreed on the 126 rows. This fixture measures acceptance and successful payload length, without a timing claim.

For the candidate, every successful size estimate equals the encoded byte count. When the tree cannot be encoded, the infallible size accessor returns `usize::MAX`, consistent with its unrepresentable-length sentinel. The public append method returns a serialization error and preserves existing bytes in its destination. These observations apply to pbrs's official-generator runtime.

All 105 message-map cases from the previous evidence set were also played through the new candidate. Exactly two outputs changed. After 99 wrappers, the optional map child still reads as 71 and the required child under partial parsing still reads as 0. The candidate now rejects both serializations, like Google. The earlier required-field differences for overwritten or incrementally completed map values remain separate. [Earlier map results](https://github.com/mingley/pure-protobuf/tree/8b95739767445025618c5c793e3d88cc6cd3918c/docs/evidence/kernel-map-message-defaults-20261207/README.md)

The same generated Rust driver checks in-memory copy, clone and merge on singular chains at 99, 100 and 101 children and on message-valued map chains at 49, 50 and 51 values. Copy and clone preserve the leaf in every case. Google's Rust `MergeFrom` panics when its internal wire merge fails. For a singular chain, 99 merges successfully and 100 or 101 fail before modifying the destination. A chain of 51 message-valued maps can be encoded but its internal merge decode crosses the wire limit because each entry also consumes a decode frame. Both the Google and candidate runtimes reproduce these outcomes. [Google Rust merge and copy](https://github.com/protocolbuffers/protobuf/blob/v35.1/rust/upb_kernel/message.rs) · [Google C/upb merge](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/message/merge.c).

## Replay

```sh
./replay.py --baseline /absolute/path/to/baseline --candidate /absolute/path/to/candidate --output /absolute/path/to/new-directory
```

Use baseline `8b95739767445025618c5c793e3d88cc6cd3918c` and the candidate relative to it. The replay needs protoc 35.1, Cargo, Python 3.10 or newer and a C compiler. Cargo's package metadata and build-script output identify the matching C/upb library from the official `protobuf = 4.35.1-release` crate. The probes ran with Rust 1.100.0 on Linux. Each recorded result includes the input path, leaf shape and layer count. A changed result identifies the specific row and exits with an error. A supplied Cargo target directory can be reused.
