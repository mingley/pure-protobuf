# rust_out kernel ABI inventory (UK-01)

protoc v35: `libprotoc 35.1`; protoc v36: `libprotoc 36.2`. 139 upstream + corpus protos generated per protoc, compiled against pbrs as the `protobuf` crate. **Fixed** is the kernel of the `fixed-kernel` feature.

## Item status

| Status | Default | Fixed |
|---|---:|---:|
| implemented | 34 | 34 |
| stub | 5 | 5 |
| missing | 0 | 0 |

## Known stubs (acceptance checklist)

- `ExtensionRegistryPtr`, default: curated: type alias only; no extension registry; src/runtime/extension.rs:2; 0 gencode uses
- `ExtensionRegistryPtr`, fixed: curated: type alias only; no extension registry; src/runtime/extension.rs:2; 0 gencode uses
- `MessageViewInterop::__unstable_wrap_raw_message`, default: curated: unimplemented! default; src/runtime/interop.rs:23; 0 gencode uses
- `MessageViewInterop::__unstable_wrap_raw_message`, fixed: curated: unimplemented! default; src/runtime/interop.rs:23; 0 gencode uses
- `MessageViewInterop::__unstable_wrap_raw_message_unchecked_lifetime`, default: curated: unimplemented! default; src/runtime/interop.rs:29; 0 gencode uses
- `MessageViewInterop::__unstable_wrap_raw_message_unchecked_lifetime`, fixed: curated: unimplemented! default; src/runtime/interop.rs:29; 0 gencode uses
- `MiniTableExtensionPtr`, default: curated: type alias only; no extension table/link support; src/runtime/extension.rs:1; 0 gencode uses
- `MiniTableExtensionPtr`, fixed: curated: type alias only; no extension table/link support; src/runtime/extension.rs:1; 0 gencode uses
- `debug_string`, default: curated: constant "<msg>"; src/runtime/interop.rs:89; 4368 gencode uses
- `debug_string`, fixed: curated: constant "<msg>"; src/runtime/interop.rs:89; 4368 gencode uses

## Compile errors (cargo check per protoc)

- v35, default: 0 errors
- v36, default: 0 errors
- v35, fixed: 0 errors
- v36, fixed: 0 errors

## Generation failures

None: every proto generated under both protocs.

## Missing items (named by gencode, absent from pbrs)

None.

## Regenerating

```bash
python3 scripts/rust-out-abi.py
python3 scripts/rust-out-abi.py --verify   # fail on drift
```
