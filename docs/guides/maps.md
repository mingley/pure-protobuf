# Ordered maps

Use `Config::btree_map(paths)` (added in `pbrs` `0.2.1`) for unique map storage
with keys in order.

For `proto/inventory.proto`:

```proto
syntax = "proto3";
package example;
message Inventory { map<string, int32> stock = 1; }
```

Select the field in `build.rs`:

```rust
pbrs::codegen::Config::new()
    .btree_map([".example.Inventory.stock"])
    .compile_protos(&["proto/inventory.proto"], &["proto"])?;
```

After including the generated `mod.rs`, use the usual pbrs accessors:

```rust
let mut inventory = example::Inventory::new();
inventory.stock_mut().insert("pens", 4);
assert_eq!(inventory.stock().get("pens"), Some(4));
assert!(inventory.stock_mut().remove("pens"));
```

Generated string-key maps accept an owned `String`, a borrowed `&str` or
a `ProtoString`. Move a long key into the map when the caller has finished
using it. Both the default map and an ordered map can reuse its buffer,
including any spare capacity it holds. [CPU and allocation costs by map size](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/owned-map-keys-20261207/README.md)

```rust
let mut inventory = example::Inventory::new();
let key = String::from("spare-parts-for-the-west-distribution-center");
inventory.stock_mut().insert(key, 12);
```

`stock()` returns `TreeMapView`, `stock_mut()` returns `TreeMapMut`, and
`set_stock()` accepts `TreeMap`. Storage contains a real
`std::collections::BTreeMap`. Iteration follows key order. Later decoded entries
replace earlier values with the same key; removal erases that key completely.
Ordinary, unselected `Map` fields retain their existing behavior.

## Build a default map from owned entries

With default code generation, the setter accepts a `pbrs::Map`. Converting
a nonempty `Vec<(K, V)>` into the map transfers its allocation and capacity.
This is useful when a service already has a batch of typed entries. For the
`Inventory` schema above, generate `stock` with the default map layout.

```rust
let mut inventory = example::Inventory::new();
let entries = vec![("pens".into(), 4), ("pens".into(), 7)];
inventory.set_stock(entries.into());
assert_eq!(inventory.stock().get("pens"), Some(7));
assert!(inventory.stock_mut().remove("pens"));
assert_eq!(inventory.stock().get("pens"), Some(4));
```

Entries retain their wire order. A later duplicate hides the earlier value
until removal. Use ordinary `insert` when a replacement should overwrite the
previous value. A nonempty vector with excess capacity keeps that memory for
the life of the map. If your application starts with a `HashMap`, include the
cost of converting its keys and collecting the entries when comparing with
Prost's direct field assignment. [Generated map construction measurements](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/map-bulk-construction-20261207/README.md)

### Copy a borrowed application map

If a handler must keep its `HashMap<String, i32>`, iterate it by reference and
convert each key directly into the generated field type. This skips cloning the
source table and its strings. The following uses the default `Inventory.stock`
map and a unique key for each entry.

```rust
fn inventory_from_stock(stock: &std::collections::HashMap<String, i32>) -> example::Inventory {
    let entries: Vec<_> = stock.iter().map(|(k, &v)| (k.as_str().into(), v)).collect();
    let mut inventory = example::Inventory::new();
    inventory.set_stock(entries.into());
    inventory
}
```

For `map<string, string>`, convert both borrowed strings with
`(k.as_str().into(), v.as_str().into())`. Short strings fit inline in the
generated entries. Long strings need their own buffers because the caller
keeps the originals. A handler that owns the source can move long strings
with `.into_iter().map(|(k, v)| (k.into(), v.into()))`. HashMap iteration
order can vary across maps and processes. [Borrowed and owned source costs against Prost](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/map-bulk-construction-20261207/hashmap-stages.md)

## Select fields

Selectors use protobuf names and match whole name components. A leading dot
selects a package, message or field prefix; other paths select suffixes:

| Selector | Selects |
|---|---|
| `.` | Every map field |
| `.example.Inventory` | Maps in that message and its nested messages |
| `Inventory.stock` or `stock` | Matching suffixes across packages |

Match the map field itself, such as `.example.Inventory.stock`, rather than
its synthetic entry or `value` field. `*` is literal. Each `btree_map()` call
replaces the previous selection; an empty iterator clears it. The plugin
option is `--pbrs_opt=btree_map=.example.Inventory.stock`.

## Parents and cached wire

Regenerate ancestor bindings with matching selectors. Newly generated singular
paths to selected map descendants become eager: parsing constructs those
children, and encoding reaches their ordered storage. Repeated children and
map values already use owned storage.

Older or differently configured lazy parents can still forward original,
unsorted or duplicate entries. Reading a child does not clear that wire;
mutations clear only the caches they touch. An ordered child view does not
guarantee normalized parent output. Explicit `LazyMsg` caches, including
`from_parsed`, keep their established raw wire behavior too. An `extern_path`
provider must generate its own selected storage; caller configuration cannot
change its fields or cached originals.

## Costs and encoding

pbrs writes explicit default key/value fields inside map entries. Prost may
omit them, so equal decoded maps can have different valid bytes.

String queries and view conversions may allocate. `TreeMap::from(view)` and
`TreeMapMut::copy_from_view` clone the actual tree, retaining `ProtoBytes`
owners for [selected byte values](bytes.md). Iterator `copy_from` requires owned
or convertible values; borrowed byte slices copy their payloads. Compare
parsing, lookup, mutation and encoding with representative inputs before
choosing a profile.

The [consumer proof](../../tests/proof/ordered_maps/README.md) records selectors,
duplicate winners, parent boundaries, mutation, JSON/text and shared-byte
controls. These functional checks establish no comparative performance ranking.
