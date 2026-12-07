# Sparse field numbers in official Rust-generated bindings

On a proto2 message with fields 1, 64 and 4095, parsing the bytes `08 01 f8 ff 01 07` with pbrs at `6efb67c` preserves the wire but leaves the `far` getter at its default of zero. The corrected runtime returns `far() == 7`. In the other direction, the old `set_near(7)` emits tag 2. The corrected writer emits tag 64. Both results match Google's Rust and C/upb APIs.

The MiniDescriptor character `~` represents digit 31 in a field-number skip. A skip beginning with this digit arises when the difference from the preceding field is congruent to 31 modulo 32. Skipping it misnumbers that field and can shift every following entry. After the field section ends at `^`, `~` separates oneofs. The correction applies to the field-number section. [Google descriptor constants](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/mini_descriptor/internal/wire_constants.h#L47-L60) · [Google message descriptor parser](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/mini_descriptor/decode.c#L488-L519).

| Outcome matching both pinned Google peers | Baseline | Corrected |
| --- | ---: | ---: |
| Typed presence and value plus exact serialized bytes | 25/51 | 51/51 |

The original Rust bindings exercise generated setters, getters, presence and wire round trips. The direct C peer builds both tables from protoc's own mini descriptors and uses its native getters, decoder and encoder. Cases include skip distances 30, 31, 32, 63 and 1023, adjacent unknown tags, two oneofs, and the highest legal field number 536870911. The proof measures correctness.

## Replay

Use protoc 35.1, Rust/Cargo, Python 3.10 or newer, and a C compiler. Use source checkouts at `6efb67c67a7bc32fb32e82a23a32b729a49d8b8f` for the baseline and `35cb2e07b7d383245fff8323ff27c412cca178f0` for the corrected runtime. The replay reuses the existing Google peer build helpers to select the C library linked by the exact crates.io package `protobuf 4.35.1-release`. Results were verified on Linux with Rust 1.100.0. Set `CARGO_TARGET_DIR` to reuse a build cache.

```sh
python3 replay.py --repo /path/to/pure-protobuf --baseline /path/to/6efb67c --candidate /path/to/sparse-fix --output /path/to/new-directory
```
