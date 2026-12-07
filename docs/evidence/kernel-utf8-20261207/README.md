# Edition 2023 UTF-8 validation in the official Rust generator path

Protoc 35.1 emitted the Rust bindings for the supplied schema. Identical bindings and input bytes ran through the public parse and serialize methods against pbrs and the official protobuf 4.35.1-release Rust crate. The direct C oracle used the crate's unmodified upb archive, its public MiniTable builder, the generated descriptor strings, and `upb_Decode`. Both Google paths agreed on all 54 cases. Every input accepted by a generated Rust binding serialized back to its input bytes. These outcomes cover binary parsing only.

| Local build | Agreement with Google C/upb |
| --- | ---: |
| Stock pbrs da798cc79bc2b5cd65d4e115a0c0d789d81bbd16 | 44/54 |
| Candidate relative to that source | 52/54 |

The candidate verifies each repeated string element under a uniform VERIFY policy and uses the linked map entry's policy for the key and value. It recognizes a uniform string policy whether protoc encodes a message flag or individual string flags. All valid multibyte, empty, explicit NONE and bytes controls agreed with Google. A map with a verified string key and a bytes value rejects invalid key bytes and preserves opaque value bytes.

Two failures remain in `Mixed`, where sibling strings actually select different policies. For `strict = 1` the bytes `0a 01 ff` are accepted by pbrs. For `strict_many = 3` the bytes `1a 01 ff` are also accepted. Google rejects both. A field-level representation is still needed to support these mixed policies while preserving the publicly reachable MiniField type.

The official Editions feature specifies VERIFY and NONE. The pinned C MiniTable builder implements the per-field verification flag, and the reflection encoder may choose field flags when the containing message also has non-string fields. [Editions feature reference](https://protobuf.dev/editions/features/#utf8_validation) · [Google C MiniTable decoder](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/mini_descriptor/decode.c) · [Google reflection descriptor builder](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/reflection/message_def.c).

### Why the two mixed-field cases remain open

At `84a79e8`, the generated Rust consumer reproduced both mismatches with strict and partial parsing. On accepted inputs, the four singular/repeated string accessors return `&ProtoStr` with the original bytes. Converting those bytes to Rust `str` fails for invalid UTF-8. The opaque bytes accessor returns its original payload, including invalid UTF-8.

Protoc emits `$1TE` for a verified singular string and a permissive repeated string, and `$1ET` for the reverse. The C peer enforces the opposite fields. The pbrs table builder produces identical public field data and `enforce_utf8 = false` for both descriptors. The policy probe compares the two tables directly. Of the 36 generated descriptor combinations, 16 mix the two policies. Distinguishing the wire behavior requires keeping field-level information after construction.

The pinned Rust generator passes the MiniDescriptor to the table builder once, links the table, and returns the cached `MiniTablePtr`. It emits the serialized file descriptor into a separate static. Its generated message parser receives no reference to that static. An implementation retaining public table literals, the single-pointer handle and unmodified upstream bindings needs a way to carry the policy throughout the table's lifetime. [Google Rust table generation](https://github.com/protocolbuffers/protobuf/blob/v35.1/src/google/protobuf/compiler/rust/message.cc#L223-L266) · [Google file descriptor generation](https://github.com/protocolbuffers/protobuf/blob/v35.1/src/google/protobuf/compiler/rust/generator.cc#L157-L179).

With the public generated getters, Google Rust and C/upb agreed on all 72
field checks across those 36 schemas. At `e756bdd`, pbrs agreed on 56.
Every mismatch accepted invalid UTF-8 in a verified field. A trial storing
policy on each field matched all 72 decisions and all 54 wire inputs.
It made existing external `MiniField` literals fail to compile. The
external ownership test also reconstructed a manual table at exactly the
same field and table addresses as a generated table. A transition to a
versioned field representation remains open.
[Typed decisions, ownership test and replay](mixed-ownership/README.md)

## Reproduction

Use protoc 35.1, Cargo, Python 3.10 or newer and a C compiler. Supply two existing pbrs source trees and a new output directory. The baseline is commit `da798cc79bc2b5cd65d4e115a0c0d789d81bbd16` and the candidate is that source plus the uniform UTF-8 fix.

```sh
./replay.py --baseline /absolute/path/to/stock --candidate /absolute/path/to/candidate --output /absolute/path/to/new-output
```

The runner checks each input and each backend's exact outcome in `results.csv`, including the two known differences. It checks every generated policy row against `policy/results.csv`. An unexpected change exits with an error identifying the row. The output directory contains the generated Rust, consumer manifests, and observed CSVs. The Google C header comes from the pinned registry package identified by Cargo metadata. The archive comes from that same package's build-script output for this build. A shared Cargo target directory is supported.

This session used Rust 1.100.0, protoc 35.1 and the cached crates.io dependencies. The candidate passed all 182 library and 48 upb_kernel tests, including the new regression, plus library Clippy with warnings denied.

## Field flags and message defaults

The pinned C encoder only sets a field-level flip to turn verification on when the message flag is off. Its MiniTable builder rejects the synthetic descriptor `$M1T`, which tries to flip a string under message-wide VERIFY. Both C/upb rules and actual protoc output matter here. An additional 36 generated tables cover file defaults VERIFY and NONE, all nine inherited/explicit policy pairs for one singular and one repeated string, and an optional bytes field. The direct C decoder checked both fields independently. The candidate's inspected table policy enabled verification exactly when both strings required it. It kept permissive fields permissive in all 36 tables. Mixed strict fields remain the two documented failures in the main parse fixture. [Google descriptor encoder](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/mini_descriptor/internal/encode.c)

The replay writes the 36 observed rows to `policy.csv`. The policy generator also checks the C builder's diagnostic for the invalid message-wide and field-level flag combination.
