# Sort map keys and fill maps in bulk

Generate a `map` field that iterates in key order, or load a large batch into
an ordinary map without extra work. For everyday use, see
[Maps](messages.md#maps) in the message guide.

**On this page**

- [Keep keys in order](#keep-keys-in-order)
- [Selectors](#selectors)
- [When the output can still be unsorted](#when-the-output-can-still-be-unsorted)
- [Fill an ordinary map in bulk](#fill-an-ordinary-map-in-bulk)

The examples use `proto/inventory.proto`.

```proto
syntax = "proto3";
package example;
message Inventory { map<string, int32> stock = 1; }
```

## Keep keys in order

An ordinary map has no defined order. Select a field with `btree_map` to store
it in a `std::collections::BTreeMap`.

```rust
pbrs::codegen::Config::new()
    .btree_map([".example.Inventory.stock"])
    .compile_protos(&["proto/inventory.proto"], &["proto"])?;
```

The accessors work the same way. Iteration now follows the keys.

```rust
let mut inventory = example::Inventory::new();
inventory.stock_mut().insert("pens", 4);
inventory.stock_mut().insert("ink", 1);

assert_eq!(inventory.stock().get("pens"), Some(4));
let keys: Vec<_> = inventory.stock().iter().map(|(key, _)| key.to_string()).collect();
assert_eq!(keys, ["ink", "pens"]);
assert!(inventory.stock_mut().remove("pens"));
```

The types change: `stock()` returns a `TreeMapView`, `stock_mut()` a
`TreeMapMut`, and `set_stock()` takes a `TreeMap`.

Choose this for the order, not for speed. The
[tests](../../tests/proof/ordered_maps/README.md) check behavior and do not
measure it against the default map.

<a id="select-fields"></a>

## Selectors

| Selector | Selects |
| --- | --- |
| `.` | Every map field |
| `.example.Inventory` | Maps in that message and in messages nested in it |
| `Inventory.stock` | Every map field whose name ends that way |

Name the map field itself, not its entry or value. Each call to `btree_map()`
replaces the previous selection. The plugin option is
`--pbrs_opt=btree_map=.example.Inventory.stock`.

<a id="parents-and-cached-wire"></a>
<a id="costs-and-encoding"></a>

## When the output can still be unsorted

A message normally writes an unread child back as it arrived, with its entries
in their original order. To avoid that, the generator builds singular children
that contain a selected map during parsing, so they are always sorted. This
takes effect only in code generated with the same selection.

Regenerate every message that contains the map. A parent that you generated
earlier, or that comes from another crate, can still forward unsorted or
duplicate entries.

Sorted maps do not make the bytes comparable across libraries. For example,
pbrs always writes the key and value of an entry, and Prost can leave out
defaults.

<a id="build-a-default-map-from-owned-entries"></a>

## Fill an ordinary map in bulk

`insert` accepts a `&str` or a `String`. If you have finished with a long key,
pass the `String`, and the map takes over its buffer.

To replace the whole map, hand over a vector of entries. The map takes over its
allocation.

```rust
let mut inventory = example::Inventory::new();
let entries = vec![("pens".into(), 4), ("ink".into(), 1)];
inventory.set_stock(pbrs::Map::from(entries));
assert_eq!(inventory.stock().get("pens"), Some(4));
```

If a key appears twice, the last entry wins. The vector's spare capacity stays
allocated as long as the map.

<a id="copy-a-borrowed-application-map"></a>

If you must keep your own `HashMap`, convert the entries by reference. This
avoids cloning the table and its strings first.

```rust
fn inventory_from_stock(stock: &std::collections::HashMap<String, i32>) -> example::Inventory {
    let entries: Vec<_> = stock.iter().map(|(k, &v)| (k.as_str().into(), v)).collect();
    let mut inventory = example::Inventory::new();
    inventory.set_stock(pbrs::Map::from(entries));
    inventory
}
```

If you no longer need the table, use `into_iter()` and move the strings.

Prost generates a `HashMap` field, so assigning an existing `HashMap` costs it
nothing, while pbrs has to convert the entries. Include that step when you
compare. See the measurements for
[construction](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/map-bulk-construction-20261207/README.md),
[borrowed and owned tables](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/map-bulk-construction-20261207/hashmap-stages.md)
and [owned keys](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/owned-map-keys-20261207/README.md).

## Next steps

- [Use generated messages](messages.md) for all other field types.
- [Share large bytes fields](bytes.md), including the values of a map.
- [Set up code generation](codegen.md).
