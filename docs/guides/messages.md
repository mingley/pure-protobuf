# Use generated messages

Create, read, edit and encode the Rust types that `pbrs` generates. If you have
not generated any yet, start with [your first message](first-message.md).

**On this page**

- [Cheat sheet](#cheat-sheet)
- [Create a message](#create-a-message)
- [Encode and parse](#encode-and-parse)
- [Numbers, strings and bytes](#numbers-strings-and-bytes)
- [Presence](#presence)
- [Nested messages](#nested-messages)
- [Lists](#lists)
- [Maps](#maps)
- [Oneofs](#oneofs)
- [Enums](#enums)
- [Copy, merge and compare](#copy-merge-and-compare)
- [Unknown fields](#unknown-fields)
- [JSON and text format](#json-and-text-format)
- [Pack a message in Any](#pack-a-message-in-any)

## Cheat sheet

Every example on this page uses this schema.

```protobuf
syntax = "proto3";
package shop;

enum Status {
  STATUS_UNSPECIFIED = 0;
  STATUS_PAID = 1;
  STATUS_SHIPPED = 2;
}

message Item {
  string sku = 1;
  uint32 quantity = 2;
}

message Order {
  string id = 1;
  optional string note = 2;
  bytes receipt = 3;
  Status status = 4;
  Item gift = 5;
  repeated Item items = 6;
  repeated int64 discounts = 7;
  map<string, int32> stock = 8;
  oneof payment {
    string card = 9;
    Item voucher = 10;
  }
}
```

Fields are private. You reach them through methods named after the field.

| Field | Read | Write |
| --- | --- | --- |
| `string id` | `id() -> &ProtoStr` | `set_id("A-1")` |
| `optional string note` | `note()`, `has_note()`, `note_opt()` | `set_note("hi")`, `clear_note()` |
| `bytes receipt` | `receipt() -> &[u8]` | `set_receipt(vec![1, 2])` |
| `Status status` | `status() -> Status` | `set_status(Status::Paid)` |
| `Item gift` | `gift() -> ItemView`, `has_gift()`, `gift_opt()` | `set_gift(item)`, `gift_mut()`, `clear_gift()` |
| `repeated int64 discounts` | `discounts() -> RepeatedView` | `set_discounts([5, 10])`, `discounts_mut()` |
| `map<string, int32> stock` | `stock() -> MapView` | `stock_mut().insert("pens", 4)` |
| `oneof payment` | `payment() -> PaymentOneof`, `payment_case()` | `set_card("4242")`, `voucher_mut()` |

Messages themselves have these operations. They come from traits, so bring them
into scope with `use pbrs::prelude::*;`.

| Task | Call |
| --- | --- |
| Create | `Order::new()` or `proto!(Order { id: "A-1" })` |
| Encode | `order.serialize()?` or `order.encode(&mut buffer)?` |
| Parse | `Order::parse(&bytes)?` |
| Reset to empty | `order.clear()` |
| Merge | `order.merge_from(other.as_view())` |
| JSON | `order.to_json()?`, `Order::from_json(text)?` |

If a method name would collide with another field, the generator adds a suffix.
The [layout reference](../codegen-layout.md#rust-names) has the rules.

The remaining examples assume these imports.

```rust
use pbrs::prelude::*;
use shop::order::{PaymentCase, PaymentOneof};
use shop::{Item, Order, Status};
```

## Create a message

Start from an empty message and set fields.

```rust
let mut order = Order::new();
order.set_id("A-1");
order.set_status(Status::Paid);
order.gift_mut().set_sku("sticker");
```

Or write the whole message in one expression with the `proto!` macro. Nested
messages, lists and maps use the same syntax. Fields you leave out keep their
default.

```rust
let order = proto!(Order {
    id: "A-1",
    status: Status::Paid,
    gift: Item { sku: "sticker" },
    items: [Item { sku: "pen", quantity: 2 }, Item { sku: "ink" }],
    stock: [("pens", 4)],
});
assert_eq!(order.items().len(), 2);
```

## Encode and parse

```rust
let mut order = Order::new();
order.set_id("A-1");

let bytes: Vec<u8> = order.serialize()?;
let decoded = Order::parse(&bytes)?;
assert_eq!(decoded.id(), "A-1");
```

To reuse a buffer, append to it with `encode`. Clear it first if it should hold
only this message.

```rust
let order = Order::new();
let mut buffer = Vec::with_capacity(order.serialized_len());
buffer.clear();
order.encode(&mut buffer)?;
```

`parse` checks the whole input before it returns, including nested messages and
UTF-8. Reading a field later cannot fail. Input nested more than 100 levels deep
is an error.

<a id="parse-large-fixed-width-arrays"></a>

If your input is already a `bytes::Bytes`, call `parse_bytes` instead. Large
strings, bytes and packed lists can then share that buffer instead of being
copied. While the message lives, such a field keeps the whole input in memory.
Use `parse(&bytes)` when you keep small parts of large inputs for a long time.
The [bytes guide](bytes.md) explains the choice for `bytes` fields.

## Numbers, strings and bytes

Number and `bool` fields use the plain Rust type.

A `string` field reads as `&ProtoStr`. It compares with `&str` and prints like
one. Convert it when you need a Rust string.

```rust
let mut order = Order::new();
order.set_id("A-1");
order.set_receipt(b"paid in cash");

assert_eq!(order.id(), "A-1");
let borrowed: &str = order.id().to_str()?;
let owned: String = order.id().to_string();
assert_eq!(borrowed, owned);
assert_eq!(order.receipt(), b"paid in cash");
```

`to_str` returns a `Result` because some schemas allow strings that are not
valid UTF-8. For proto3 strings, `parse` has already rejected those.

String setters take `&str`, `String`, `Arc<str>` and similar types. Bytes
setters take slices, `Vec<u8>` and `bytes::Bytes`. Passing an owned value moves
it in and avoids a copy.

## Presence

A field has presence if it can tell "not set" from "set to the default". These
have it: `optional` fields, message fields, members of a oneof, and by default
all singular fields in proto2 and Editions. They get three extra methods.

```rust
let mut order = Order::new();
assert!(!order.has_note());
assert_eq!(order.note(), "");
assert_eq!(order.note_opt(), None);

order.set_note("");
assert!(order.has_note());
assert!(order.note_opt().is_some());

order.clear_note();
assert!(!order.has_note());
```

The plain getter always returns a value. If the field is not set, you get the
default, including a default declared in a proto2 or Editions schema.

A proto3 field without `optional`, such as `id`, has no `has_id`. Setting it to
the default is the same as not setting it, and the encoded message leaves it
out.

**Required fields.** `parse` fails if a proto2 `required` field is missing.
`serialize` does not check, so you can encode an incomplete message. To read one
back, use `parse_dont_enforce_required`.

<a id="replace-a-child-message"></a>

## Nested messages

A getter returns a view, a cheap borrowed handle with the same getters as the
message. Use the `_mut` accessor to edit in place.

```rust
let mut order = Order::new();
assert!(!order.has_gift());
assert_eq!(order.gift().sku(), "");

order.gift_mut().set_sku("sticker");
order.gift_mut().set_quantity(2);
assert!(order.has_gift());

let copy: Item = order.gift().to_owned();
order.set_gift(copy);
order.clear_gift();
```

- Calling `gift_mut()` makes the child present, even if you change nothing.
- `set_gift` replaces the whole child. An empty child is still present.
- Name a view in your own functions as `ItemView<'_>`, or call `to_owned()` to
  get an `Item`.

```rust
fn label(item: shop::ItemView<'_>) -> String {
    format!("{} x{}", item.sku(), item.quantity())
}
```

By default, the first read of a child builds it. You can
[change that when you generate](codegen.md#choose-how-nested-messages-are-stored).

<a id="repeated-fields"></a>
<a id="append-repeated-values"></a>
<a id="edit-a-repeated-number-in-place"></a>

## Lists

A `repeated` field has a read view, a mutable view and a setter that replaces
everything.

```rust
let mut order = Order::new();
order.set_discounts([5, 10]);
order.discounts_mut().push(15);
order.discounts_mut().extend([20, 25]);
order.discounts_mut().set(0, 1);

assert_eq!(order.discounts().len(), 5);
assert_eq!(order.discounts().get(0), Some(1));
assert_eq!(order.discounts().get(99), None);
let total: i64 = order.discounts().iter().sum();
assert_eq!(total, 71);
```

`set` panics if the index is out of bounds.

Lists of messages work the same way. `push_default` adds an empty message and
lets you fill it in.

```rust
let mut order = Order::new();
order.items_mut().push(proto!(Item { sku: "pen", quantity: 2 }));
order.items_mut().push_default().set_sku("ink");

for item in order.items() {
    println!("{} x{}", item.sku(), item.quantity());
}

if let Some(mut first) = order.items_mut().get_mut(0) {
    first.set_quantity(3);
}
assert_eq!(order.items().get(0).map(|item| item.quantity()), Some(3));
```

<a id="copy-a-repeated-field"></a>
<a id="reuse-or-release-a-list-of-messages"></a>

Copy, reuse or release a list:

```rust
let mut order = Order::new();
order.items_mut().push(Item::new());

let mut other = Order::new();
other.items_mut().copy_from(order.items());

order.items_mut().clear(); // Keeps the allocation for the next batch.
order.set_items(Vec::<Item>::new()); // Gives the memory back.
```

Prefer `discounts()` for reading. Taking a mutable view of a list of numbers
discards the encoded form that `pbrs` can otherwise write back without work.

<a id="choose-a-type-for-negative-numbers"></a>

**Negative numbers.** A negative `int64` or `int32` takes ten bytes on the wire. If a
new field often holds small negative numbers, declare it as `sint64` or
`sint32`. Do not change the type of an existing field, because old readers would
decode the wrong value.

<a id="compare-packed-floats-by-their-bits"></a>

**Floats.** `NaN` is not equal to itself in Rust, and `-0.0` equals `0.0`. If
the exact bits matter, compare with `to_bits()`. The binary format keeps the
bits. JSON writes every NaN as `"NaN"`.

## Maps

```rust
let mut order = Order::new();
order.stock_mut().insert("pens", 4);
order.stock_mut().insert("ink", 1);

assert_eq!(order.stock().get("pens"), Some(4));
assert!(order.stock().contains_key("ink"));
assert!(order.stock_mut().remove("ink"));

for (name, count) in order.stock() {
    println!("{name}: {count}");
}
```

To replace the whole map, pass an iterator of pairs.

```rust
let stock = std::collections::HashMap::from([("pens".to_string(), 4)]);
let mut order = Order::new();
order.set_stock(stock.into_iter());
assert_eq!(order.stock().get("pens"), Some(4));
```

Do not rely on the iteration order. For sorted keys, or to fill a map from a
large batch, see [maps](maps.md).

<a id="match-on-a-oneof"></a>

## Oneofs

Each oneof has an accessor that returns an enum to match on. The enum lives in
a module named after the message, and it borrows from the message.

```rust
let mut order = Order::new();
order.set_card("4242");

match order.payment() {
    PaymentOneof::Card(number) => println!("card {number}"),
    PaymentOneof::Voucher(item) => println!("voucher {}", item.sku()),
    _ => println!("not paid"),
}

order.voucher_mut().set_sku("GIFT-10");
assert_eq!(order.payment_case(), PaymentCase::Voucher);
assert!(!order.has_card());
```

Setting one member clears the others. The enums can gain variants, so a match
needs a `_` arm.

Each member also has the methods of an ordinary field with presence, such as
`card()`, `has_card()` and `clear_card()`.

## Enums

A generated enum is a small struct with one constant per value. The shared
prefix is removed, so `STATUS_PAID` becomes `Status::Paid`. You can
[keep the prefix](codegen.md#set-type-and-enum-names).

```rust
use pbrs::Enum;

let mut order = Order::new();
order.set_status(Status::Shipped);

match order.status() {
    Status::Paid => println!("paid"),
    Status::Shipped => println!("shipped"),
    other => println!("status {}", i32::from(other)),
}

// A newer sender can use a value this schema does not have.
let future = Status::from(99);
assert_eq!(i32::from(future), 99);
assert!(!Status::is_known(99));
```

Proto3 enums, and Editions enums by default, are open. They hold any number, so
convert with `Status::from(number)`.

Proto2 enums are closed. Convert with `Level::try_from(number)`, which fails for
undeclared numbers. When parsing meets one, it keeps it as an
[unknown field](#unknown-fields).

## Copy, merge and compare

```rust
let mut order = proto!(Order { id: "A-1", discounts: [5] });
let update = proto!(Order { status: Status::Paid, discounts: [10] });

let before = order.clone();
order.merge_from(update.as_view());
assert_eq!(order.id(), "A-1");
assert_eq!(order.status(), Status::Paid);
assert_eq!(order.discounts().len(), 2);
assert!(order != before);

order.copy_from(update.as_view()); // Replaces everything.
assert_eq!(order.id(), "");
order.clear();
```

Merging overwrites single values, appends to lists, combines maps by key and
merges nested messages. A value that is not set in the update changes nothing.
[Merge updates into a message](performance.md) covers merging encoded bytes and
errors halfway through.

Compare messages with `==`, not by their encoded bytes. The protobuf format
allows several encodings of the same message.

## Unknown fields

When a message contains a field that your schema does not have, `parse` keeps it
and `serialize` writes it back. A service can forward messages from a newer
sender without losing data.

```rust
// Field 99 does not exist in this schema.
let input = b"\x0a\x03pen\x9a\x06\x01x";
let item = Item::parse(input)?;
assert_eq!(item.sku(), "pen");
assert_eq!(item.serialize()?, input);
```

JSON leaves unknown fields out. `to_text_with_unknown` prints them with their
numbers.

## JSON and text format

Both need a Cargo feature, `json` or `text`. The default features include them.

```rust
let mut order = Order::new();
order.set_id("A-1");
order.set_status(Status::Paid);

let json = order.to_json()?;
assert_eq!(json, r#"{"id":"A-1","status":"STATUS_PAID"}"#);
assert_eq!(Order::from_json(&json)?, order);

let text = order.to_text()?;
assert_eq!(Order::from_text(&text)?, order);
```

Field names follow the
[ProtoJSON mapping](https://protobuf.dev/programming-guides/json/):
`created_at` becomes `createdAt`, `bytes` become base64, and 64-bit integers
become strings.

`from_json` rejects names it does not know. To skip them, pass `true` to
`from_json_ignore`.

```rust
let order = Order::from_json_ignore(r#"{"id":"A-1","color":"red"}"#, true)?;
assert_eq!(order.id(), "A-1");
```

## Pack a message in Any

`google.protobuf.Any` carries a message of any type together with its name. The
bundled `Any` packs every type that implements `pbrs::Name`. The other bundled
types do. For yours, [turn the trait on](codegen.md#set-type-and-enum-names).

```rust
use pbrs::wkt::{Any, Timestamp};

let mut timestamp = Timestamp::new();
timestamp.set_seconds(42);
let packed = Any::from_msg(&timestamp)?;
let decoded = packed.to_msg::<Timestamp>()?;
assert_eq!(decoded, timestamp);
```

`to_msg` fails if the type name differs. It compares the part after the last
slash and ignores the domain before it.

For error details in `pbrs-grpc`, use
`pbrs_grpc::pb::Any::pack_with(T::type_url(), &message)`.

## Next steps

- [Use extensions and runtime schemas](reflection.md) for `extend` fields and
  messages without generated types.
- [Share large bytes fields](bytes.md) instead of copying them.
- [Set up code generation](codegen.md) for storage choices, names and features.
- [Compare with Prost and C upb](../benchmarks/protobuf.md), including the
  cases pbrs loses.
