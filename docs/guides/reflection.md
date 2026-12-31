# Use extensions and runtime schemas

Read and write extension fields with typed constants, or work with messages
whose schema you only know at runtime. For ordinary fields, see
[Use generated messages](messages.md).

**On this page**

- [Typed extensions](#typed-extensions)
- [Dynamic messages](#dynamic-messages)
- [Convert generated messages](#convert-generated-messages)
- [Lists and extensions at runtime](#lists-and-extensions-at-runtime)
- [Which Value to use](#which-value-to-use)
- [Share and reload schemas](#share-and-reload-schemas)
- [Find the source of a field](#find-the-source-of-a-field)

<a id="read-and-write-typed-extensions"></a>

## Typed extensions

An extension adds a field to a message from outside its definition. The
generator emits one `ExtensionId` constant for each, following
[Google's Rust API](https://protobuf.dev/reference/rust/rust-generated/).

Save [request.proto](typed-extensions/request.proto) as `proto/request.proto`.
It uses Edition 2024 and declares eight extensions of `demo.Request`. Generate
it from `build.rs`.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new().compile_protos(&["proto/request.proto"], &["proto"])?;
    Ok(())
}
```

Then use the constants in `src/main.rs`.

```rust
mod pb {
    include!(concat!(env!("OUT_DIR"), "/request.rs"));
}

use pb::{ORIGIN, REQUEST_ID, TAGS, TRACE_ENABLED};
use pbrs::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut request = pb::Request::new();
    REQUEST_ID.set(&mut request, 42);
    ORIGIN.get_mut(&mut request).set_host("a.example");
    TAGS.get_mut(&mut request).push("blue");

    let mut received = pb::Request::parse(&request.serialize()?)?;
    assert_eq!(REQUEST_ID.get(&received), 42);
    assert_eq!(ORIGIN.get(&received).host(), "a.example");
    assert_eq!(TAGS.get(&received).len(), 1);

    // The schema declares [default = true].
    assert!(!TRACE_ENABLED.has(&received));
    assert!(TRACE_ENABLED.get(&received));
    TRACE_ENABLED.set(&mut received, false);
    assert!(TRACE_ENABLED.has(&received));
    TRACE_ENABLED.clear(&mut received);
    assert!(TRACE_ENABLED.get(&received));
    Ok(())
}
```

`get`, `set` and `clear` work for every extension. `has` does not exist for
repeated extensions. `get_mut` exists for messages and repeated extensions.

**Names.** The constant is the field name in upper snake case, at the root of
the package. If an extension is declared inside a message, its constant is in
that message's module. A name that is already taken gets a trailing underscore.

**Several files.** The extension, the message it extends and its value type can
be in different files. Generate them together, or map the others with
[`extern_path`](codegen.md#compile-several-files). Otherwise the extension gets
no constant.

**Checks and JSON.** Extensions generated together with their message are parsed
and checked like its own fields. JSON and text write them with a bracketed full
name, as in `"[demo.request_id]"`. In proto2 and Edition 2023 files, they also
have accessors on the message.

### Extensions of messages from another crate

That crate does not know your extensions, so its messages keep them as unknown
fields. The constants still work, with these limits:

- Parsing does not check them. If a record is malformed, the constant skips it,
  where Google's parser rejects the message.
- JSON output leaves them out.

The [Edition 2024 reference](../edition-2024.md#extensions) has the full rules.

<a id="read-and-edit-a-message-with-runtime-descriptors"></a>

## Dynamic messages

A `DynamicMessage` holds any message, given a descriptor of its type. You need
the `reflect` feature, which is on by default.

```toml
[dependencies]
pbrs = { version = "0.3", default-features = false, features = ["reflect"] }
```

Get the descriptors from `protoc`, or use the `FILE_DESCRIPTOR_SET` constant in
a generated file. This command compiles [person.proto](../../proto/person.proto).

```sh
protoc -I proto --include_imports --descriptor_set_out=person.fds proto/person.proto
```

Load the descriptors once, look up the field once, then edit as many messages
as you like.

```rust
use pbrs::{DescriptorPool, DynamicMessage, Serialize, Value};
use std::sync::Arc;

fn rename_people<'a>(
    descriptors: &[u8],
    messages: impl IntoIterator<Item = &'a [u8]>,
    name: &str,
) -> Result<Vec<Vec<u8>>, Box<dyn std::error::Error>> {
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(descriptors)?);
    let person = pool.get_message("example.Person").ok_or("missing example.Person")?;
    let field = person.field_by_name("name").ok_or("missing name")?.number;
    let mut output = Vec::new();
    for wire in messages {
        let mut message = DynamicMessage::parse_with_pool(person.clone(), Some(pool.clone()), wire)?;
        message.set(field, Value::String(name.into()));
        output.push(message.serialize()?);
    }
    Ok(output)
}
```

Always pass the pool. `parse_with_pool` then compiles the field table once and
reuses it. `parse_with` has no pool and builds the table again on every call.

A dynamic message has these methods, all taking a field number:

| Task | Method |
| --- | --- |
| Read | `get_singular`, `get_repeated`, `get_map`, `has` |
| Write | `set`, `push`, `insert_map`, `clear_field` |
| JSON and text | `to_json`, `from_json_with_pool`, `to_text`, `from_text_with_pool` |

### Convert generated messages

`from_message` copies a generated message into a dynamic one. `to_message`
copies it back. Both go through the binary format.

```rust
use pbrs::{DescriptorPool, DynamicMessage, Value};
use std::sync::Arc;

let pool = Arc::new(DescriptorPool::from_file_descriptor_set(shop::FILE_DESCRIPTOR_SET)?);
let mut item = shop::Item::new();
item.set_sku("pen");

let mut dynamic = DynamicMessage::from_message(pool, &item)?;
dynamic.set(2, Value::Uint32(3));
let item: shop::Item = dynamic.to_message()?;
assert_eq!((item.sku().to_str()?, item.quantity()), ("pen", 3));
```

<a id="read-and-append-a-repeated-extension"></a>

## Lists and extensions at runtime

`push` appends to a repeated field. For an extension, ask the pool for its
descriptor by full name. This function appends to the repeated `int32` extension
in [Google's Edition 2024 test schema](../../vendor/google/rust/test/extensions.proto).

```rust
use pbrs::{DescriptorPool, DynamicMessage, Serialize, Value};
use std::sync::Arc;

fn append_reading(
    pool: &Arc<DescriptorPool>,
    wire: &[u8],
    reading: i32,
    output: &mut Vec<u8>,
) -> Result<usize, Box<dyn std::error::Error>> {
    let (host, field) = pool
        .get_extension("third_party_protobuf_rust_test.repeated_i32_extension")
        .ok_or("missing repeated_i32_extension")?;
    let mut message = DynamicMessage::parse_with_pool(host, Some(pool.clone()), wire)?;
    let previous = message.get_repeated(field.number).unwrap_or_default().len();
    message.push(field.number, Value::Int32(reading));
    output.clear();
    message.encode(output)?;
    Ok(previous)
}
```

Generate its descriptors from the repository root with `protoc` 35.1. An older
`protoc` may not accept Edition 2024.

```sh
protoc -Ivendor/google --descriptor_set_out=extensions.fds rust/test/extensions.proto
```

On a message, `get_extension(number)` returns single values only. Use
`get_repeated(number)` for a list. `clear_extension(number)` removes either.

<a id="which-value-should-i-push"></a>

### Which Value to use

Match the variant to the type in the schema.

| Protobuf type | Dynamic value | Typed extension |
| --- | --- | --- |
| `int32`, `sint32`, `sfixed32` | `Value::Int32` | `i32` |
| `int64`, `sint64`, `sfixed64` | `Value::Int64` | `i64` |
| `uint32`, `fixed32` | `Value::Uint32` | `u32` |
| `uint64`, `fixed64` | `Value::Uint64` | `u64` |
| `float`, `double` | `Value::Float`, `Value::Double` | `f32`, `f64` |
| `bool` | `Value::Bool` | `bool` |
| `enum` | `Value::Enum`, holding the number | The enum type |
| `string`, `bytes` | `Value::String`, `Value::Bytes` | `ProtoStr`, `[u8]` |
| Message | `Value::Message` | The message type |

**A wrong variant is not an error.** `push` accepts it, and a packed list then
leaves it out of the encoded message. Take the type from the descriptor if you
do not know it.

<a id="descriptor-sharing-and-lazy-loading"></a>

## Share and reload schemas

Loading a descriptor set takes time and memory. Load each schema once and share
the `Arc<DescriptorPool>`.

`from_file_descriptor_set` keeps up to 64 sets in a process-wide cache for the
life of the process. Loading the same bytes again can reuse an entry. Two
schemas can compete for one slot, and the second is then parsed on every call,
so do not rely on the cache.

To change a schema while requests are running, clone the pool and call
`register_message` or `register_enum` on the clone. Work in progress keeps using
the old pool.

## Find the source of a field

Editors and schema browsers can show where a field is declared and its comment.
Include source information when you create the descriptors. It makes them
larger, so leave it out otherwise.

```sh
protoc -I proto --include_imports --include_source_info \
  --descriptor_set_out=person-source.fds proto/person.proto
```

```rust
use pbrs::DescriptorPool;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("person-source.fds")?;
    let pool = DescriptorPool::from_file_descriptor_set(&bytes)?;
    let person = pool.get_message("example.Person").ok_or("missing Person")?;
    let field = person.field_by_name("name").ok_or("missing name")?;
    println!("{} at {:?}", person.file_name, field.span());
    if let Some(comment) = field.leading_comments() {
        println!("{comment}");
    }
    Ok(())
}
```

A span is `[line, start_column, end_column]`, or
`[start_line, start_column, end_line, end_column]` if it covers several lines.
Numbers start at zero. An empty span means there is no location.

For all locations in a file, call `source_code_info()` on
`pool.get_file("person.proto")`.

## Next steps

- [Use generated messages](messages.md) when you know the schema at build time.
- [Check Edition 2024 behavior](../edition-2024.md), including extension limits.
- [Merge updates](performance.md#dynamic-messages) into a dynamic message.
