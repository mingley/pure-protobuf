//! Inspect default-valued map entries without changing the timed RPC corpus.
use super::{Inputs, Pair};
use crate::prost_types::{Entity, MapHeavy, TypedValue, typed_value::Kind};
use crate::{maps, native, touch_maps_native, touch_maps_prost, workloads::Specimen};
use pbrs::{Parse, Serialize};
use prost::Message;
use serde_json::{Value, json};

fn prepare(value: MapHeavy) -> Pair<native::MapHeavy, MapHeavy> {
    let pair = Pair::prepare(value.clone(), touch_maps_native, touch_maps_prost, true);
    // Check against the original collection too. Both decoders must retain
    // even an empty outer entry and agree on oneof presence.
    pair.validate_prost(&value);
    pair
}

fn entry(value: MapHeavy) -> Value {
    let pair = prepare(value);
    let prost = pair.prost.encode_to_vec();
    let native = pair.native.serialize().unwrap();
    pair.validate_native(&native::MapHeavy::parse(&native).unwrap());

    // Single-entry messages avoid depending on either map's iteration order.
    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    json!({"prost": hex(&prost), "pbrs": hex(&native)})
}

/// The original, default-valued fixture for diagnostics at a fixed codec.
/// The four-profile RPC comparison uses [`Inputs::prepare`] instead.
pub fn original_map_pair(entries: usize) -> Pair<native::MapHeavy, MapHeavy> {
    prepare(maps(entries))
}

/// Compare both fixture families and show isolated wire examples. No timing.
pub fn map_default_report() -> Value {
    let fixtures = [8, 64, 512].map(|n| {
        json!({
            "specimen": format!("maps.n{n}"),
            "original": original_map_pair(n).report(),
            "current": Inputs::prepare(Specimen::Maps(n)).report(),
        })
    });

    let count = |key: &str| {
        entry(MapHeavy {
            counts: [(key.to_owned(), 0)].into(),
            ..Default::default()
        })
    };
    let entity = |key, revision| {
        entry(MapHeavy {
            entities: [(
                key,
                Entity {
                    revision,
                    ..Default::default()
                },
            )]
            .into(),
            ..Default::default()
        })
    };
    let typed = |kind| {
        entry(MapHeavy {
            values: [("k".to_owned(), TypedValue { kind })].into(),
            ..Default::default()
        })
    };
    json!({
        "fixtures": fixtures,
        "wire_hex": {
            "zero_value": count("k"),
            "default_entry": count(""),
            "zero_key": entity(0, 1),
            "empty_message": entity(1, 0),
            "empty_typed_value": typed(None),
            "explicit_false": typed(Some(Kind::Boolean(false))),
        },
    })
}
