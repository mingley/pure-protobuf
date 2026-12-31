# Merge updates into a message

Apply a partial update to a message you hold, from another message or from
encoded bytes. This page also shows how to send an update and apply it locally
without parsing your own output.

**On this page**

- [Choose a call](#choose-a-call)
- [Send an update and apply it](#send-an-update-and-apply-it)
- [When an update sets a field to zero](#when-an-update-sets-a-field-to-zero)
- [Keep the original if a merge fails](#keep-the-original-if-a-merge-fails)
- [Dynamic messages](#dynamic-messages)
- [What it costs](#what-it-costs)

## Choose a call

| You have | You want | Call |
| --- | --- | --- |
| A message | To apply it | `current.merge_from(update.as_view())` |
| Encoded bytes | To apply the fields in them | `current.merge_from_bytes(&bytes)?` |
| Encoded bytes | To replace the old contents | `current.clear_and_parse(&bytes)?` |

A merge overwrites single values, appends to lists, combines maps by key and
merges nested messages. Fields that are not in the update keep their value.

<a id="keep-the-payload-and-the-message"></a>

## Send an update and apply it

Encode the update, then merge from the message you still have. There is no need
to parse the bytes you just wrote.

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

        // Send the payload here, before the next clear.
        assert_eq!((current.seconds(), current.nanos()), (seconds, 42));
    }
    Ok(())
}
```

`encode` appends, so clear the buffer between messages. If the receiver needs
its own vector, use `update.serialize()?` instead.

<a id="when-the-original-bytes-matter"></a>

## When an update sets a field to zero

`Timestamp.seconds` has no [presence](messages.md#presence). A typed update with
zero seconds looks the same as one without seconds, so merging it changes
nothing.

Encoded bytes can say more. The bytes `[8, 0]` set `seconds` to zero, and
`merge_from_bytes` applies that. If this difference matters, merge the original
bytes, or declare the field `optional`.

<a id="keep-the-original-on-a-failed-merge"></a>

## Keep the original if a merge fails

`merge_from_bytes` can apply some fields before it finds an error. If an update
must apply fully or not at all, merge into a copy.

```rust
use pbrs::{ClearAndParse, ParseError, wkt::Timestamp};

fn apply_update(current: &mut Timestamp, bytes: &[u8]) -> Result<(), ParseError> {
    let mut next = current.clone();
    next.merge_from_bytes(bytes)?;
    *current = next;
    Ok(())
}

fn main() -> Result<(), ParseError> {
    let mut current = Timestamp::new();
    current.set_seconds(42);

    // Complete seconds, then nanos cut off in the middle.
    assert!(apply_update(&mut current, &[8, 7, 16, 0x80]).is_err());
    assert_eq!(current.seconds(), 42);

    apply_update(&mut current, &[8, 7, 16, 1])?;
    assert_eq!((current.seconds(), current.nanos()), (7, 1));
    Ok(())
}
```

If you discard the message on error anyway, skip the copy.

<a id="what-happens-with-runtime-descriptors"></a>

## Dynamic messages

A [`DynamicMessage`](reflection.md#dynamic-messages) follows the same rules.
Take [`Person`](../../proto/person.proto) with `id = 150` and `email = "old"`.
In the schema, `email` is `optional` and `id` is not.

| Update | Result |
| --- | --- |
| `update.set(1, Value::Int32(0))`, then merge | `id` stays 150 |
| `update.set(3, Value::String("".into()))`, then merge | `email` becomes empty |
| `current.merge_from_bytes(&[8, 0])?` | `id` becomes 0 |

<a id="what-gets-faster"></a>

## What it costs

`merge_from` copies field by field and does not go through encoded bytes.
Bindings generated before 0.3 can still encode the source first, so regenerate
them.

These results come from single-machine tests in December 2026. They compare
ways of using pbrs with each other, not with another library.

- Encoding an ID and merging the typed message used
  [39% to 41% less CPU](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/merge-input-20261213/README.md)
  than encoding it and merging the bytes.
- `merge_from_bytes` borrows its input. Copying a payload to a second buffer
  first used [2.16 to 2.37 times the CPU](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/merge-input-20261213/copy/README.md)
  for a small ID.
- Merging a 520-byte message in 80 pieces used
  [52% to 56% more CPU](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/varint-merge-20261213/splits/README.md)
  than one call.

## Next steps

- [Use generated messages](messages.md) for all other operations.
- [Merge messages after moving from Prost](migration.md#merge-two-messages).
- [Compare pbrs with Prost and C upb](../benchmarks/protobuf.md).
