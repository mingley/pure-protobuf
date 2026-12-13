# Encode an update and merge it locally

If your application sends a protobuf update and applies the same change
locally, you can encode it once and merge from the message you still hold.
Choose the operation by what you have and what you need to keep.

| What you have | What you need | Call |
| --- | --- | --- |
| A generated update | Apply it locally | `current.merge_from(update.as_view())` |
| A generated update | Send it and apply it | `update.encode(&mut payload)?`, then `current.merge_from(update.as_view())` |
| Received protobuf bytes | Apply the fields that arrived | `current.merge_from_bytes(bytes)?` |
| Received protobuf bytes | Replace the previous contents | `current.clear_and_parse(bytes)?` |

## Keep the payload and the message

This example uses `pbrs` with its default features. The sender updates
the seconds of a timestamp. The local nanoseconds survive both updates.

```rust
use pbrs::{prelude::*, wkt::Timestamp};

fn main() -> Result<(), pbrs::SerializeError> {
    let mut current = Timestamp::new();
    current.set_nanos(42);
    let mut update = Timestamp::new();
    let mut payload = Vec::new();

    for seconds in [150, 7] {
        update.set_seconds(seconds);
        payload.clear();
        update.encode(&mut payload)?;
        current.merge_from(update.as_view());

        // Send or consume the payload before the next clear.
        assert_eq!((current.seconds(), current.nanos()), (seconds, 42));
    }
    assert_eq!(payload, [8, 7]);
    Ok(())
}
```

`encode` appends to the vector. Clearing it keeps the capacity and
prevents the next update from including the previous one. The last
assertion checks that only the second payload remains. If the receiver
needs to own a separate vector, use `update.serialize()?`.

## When the original bytes matter

`merge_from_bytes` borrows a slice for the call. If you already have
a payload in memory, pass `current.merge_from_bytes(&payload)?`.
You can reuse the payload buffer once the call returns. In a
[local ID comparison](../evidence/merge-input-20261213/copy/README.md),
copying each payload into a second reusable buffer before merging took
2.16–2.37× as much pbrs CPU as reading the original. Neither path
allocated during the measured loop.

A missing field leaves the current value alone. An explicitly encoded
zero can overwrite it. For example, `[8, 0]` sets `Timestamp.seconds`
to zero. A typed `Timestamp` with zero seconds omits the field because
it has [implicit presence](migration.md#how-do-i-merge-two-messages).
Use the original bytes when that distinction matters. A failed byte
merge may already have applied earlier fields. If a failed update must
leave the original intact, merge into a clone and keep it only on success.

## What happens with runtime descriptors?

On `main`, [`DynamicMessage`](codegen.md#read-and-edit-a-message-with-runtime-descriptors)
uses the same rule when you call `current.merge_from(update.as_view())`.
For [`Person`](../../proto/person.proto), start each row with `id = 150`
and `email = "old"`.

| Update | Result | Why |
| --- | --- | --- |
| `update.set(1, Value::Int32(0))`, then merge | `id` stays 150 | A typed update omits the implicit default. |
| `update.set(3, Value::String("".into()))`, then merge | `email` becomes an empty string | The schema marks `email` as `optional`. |
| `current.merge_from_bytes(&[8, 0])?` | `id` becomes 0 | The input explicitly supplies field 1. |

To set the local ID to zero directly, use `current.set(1, Value::Int32(0))`.
If other processes must distinguish an omitted value from a reset,
use [explicit presence](https://protobuf.dev/programming-guides/field_presence/)
in your schema.

## What gets faster

With bindings generated on `main`, simple scalar messages like
`Timestamp` can merge directly when the source has no unknown fields.
Regenerate older bindings to pick up that path. Other message shapes
and sources with unknown fields can still require a temporary encoding.

In a [local generated ID comparison](../evidence/merge-input-20261213/README.md),
keeping the encoded bytes and merging from the typed source used 39–41%
less pbrs CPU than merging those bytes immediately. The consumer started
with a valid generated message. Incoming bytes still require validation.
