//! Whole-message request/response qualification for the four RPC profiles.

use crate::{native, prost_types, workloads::Specimen, *};
use pbrs::{Parse, Serialize};
use prost::Message;
use serde_json::{Value, json};
use std::fmt::Debug;

mod defaults;
pub use defaults::{map_default_report, original_map_pair};

/// Unary returns one complete message; streaming returns four complete messages.
pub const STREAM_REPLIES: usize = 4;

/// Fully read messages of the same public schema. Encoded lengths can differ.
///
/// Call [`Pair::assert_equal_wire_work`] before cross-codec timing. Diagnostics
/// retain both lengths even when a specimen cannot enter the matrix.
pub struct Pair<N, P> {
    pub native: N,
    pub prost: P,
    /// Identity of the common prepared wire, before either codec decodes it.
    /// Map serialization order may vary on subsequent RPC encodes.
    pub input_wire_fingerprint: String,
    pub bytes: usize,
    pub native_bytes: usize,
    pub checksum: u64,
    pub read_native: fn(&N) -> u64,
    pub read_prost: fn(&P) -> u64,
}

impl<N, P> Pair<N, P>
where
    N: Parse + Serialize + Clone,
    P: Message + Default + Clone + PartialEq + Debug,
{
    fn prepare(
        prost: P,
        read_native: fn(&N) -> u64,
        read_prost: fn(&P) -> u64,
        map_wire: bool,
    ) -> Self {
        // Match input ownership and preparation: both requests are decoded
        // from the same schema-qualified wire and completely read first.
        // Fresh construction remains a separate codec workload.
        let wire = prost.encode_to_vec();
        let wire = if map_wire {
            crate::workloads::stable_map_wire(wire)
        } else {
            wire
        };
        let native = N::parse(&wire).expect("RPC native request");
        let prost = P::decode(wire.as_slice()).expect("RPC prost request");
        let checksum = read_prost(&prost);
        let native_bytes = native.serialize().unwrap().len();
        let pair = Self {
            native,
            prost,
            input_wire_fingerprint: crate::workloads::wire_fingerprint(&wire),
            bytes: wire.len(),
            native_bytes,
            checksum,
            read_native,
            read_prost,
        };
        pair.validate_native(&pair.native);
        pair.validate_prost(&pair.prost);
        pair.validate_native(&pair.native.clone());
        pair.validate_prost(&pair.prost.clone());
        pair
    }

    /// Validate every response field independently of the complete read digest.
    pub fn validate_native(&self, response: &N) {
        assert_eq!((self.read_native)(response), self.checksum);
        let wire = response.serialize().expect("RPC native response");
        assert_eq!(wire.len(), self.native_bytes);
        assert_eq!(P::decode(wire.as_slice()).unwrap(), self.prost);
    }

    pub fn validate_prost(&self, response: &P) {
        assert_eq!(response, &self.prost);
        assert_eq!((self.read_prost)(response), self.checksum);
        assert_eq!(response.encoded_len(), self.bytes);
    }

    /// Unequal byte counts must block cross-codec timing, even for equal values.
    pub fn assert_equal_wire_work(&self) {
        assert_eq!(
            self.native_bytes, self.bytes,
            "RPC encoded bytes must agree"
        );
    }

    fn report(&self) -> Value {
        json!({
            "request_bytes": self.bytes,
            "native_request_bytes": self.native_bytes,
            "response_bytes_per_message": self.bytes,
            "unary_responses": 1,
            "stream_responses": STREAM_REPLIES,
            "request_read_checksum": self.checksum,
            "response_read_checksum": self.checksum,
            "full_decoded_equality": true,
            "equal_wire_work": self.native_bytes == self.bytes,
            "input": "both decoded from common prost wire, fully read, then cloned per RPC",
        })
    }
}

pub enum Inputs {
    Query(Pair<native::Query, prost_types::Query>),
    Entities(Pair<native::EntityList, prost_types::EntityList>),
    Sparse(Box<Pair<native::Sparse, prost_types::Sparse>>),
    Maps(Pair<native::MapHeavy, prost_types::MapHeavy>),
}

// Default-valued map keys and values are serialized differently by the two
// codecs. Keep the RPC fixture's cardinality and message contents comparable
// while ensuring both sides send the same number of bytes. The codec corpus
// still exercises the original default-valued entries.
fn rpc_maps(entries: usize) -> prost_types::MapHeavy {
    let mut specimen = maps(entries);
    *specimen.counts.get_mut("count-0000").unwrap() = -1;
    let zero_key_value = specimen.entities.remove(&0).unwrap();
    assert!(specimen.entities.insert(4, zero_key_value).is_none());
    specimen
}

impl Inputs {
    pub fn prepare(specimen: Specimen) -> Self {
        match specimen {
            Specimen::Query { depth, variant } => Self::Query(Pair::prepare(
                query(depth, variant),
                touch_query_native,
                touch_query_prost,
                false,
            )),
            Specimen::Entities(n) => Self::Entities(Pair::prepare(
                entity_list(n),
                touch_entity_list_native,
                touch_entity_list_prost,
                false,
            )),
            Specimen::Sparse(v) => Self::Sparse(Box::new(Pair::prepare(
                sparse_prost(v),
                touch_sparse_native,
                touch_sparse_prost,
                false,
            ))),
            Specimen::Maps(n) => Self::Maps(Pair::prepare(
                rpc_maps(n),
                touch_maps_native,
                touch_maps_prost,
                true,
            )),
        }
    }

    pub fn report(&self) -> Value {
        match self {
            Self::Query(p) => p.report(),
            Self::Entities(p) => p.report(),
            Self::Sparse(p) => p.report(),
            Self::Maps(p) => p.report(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workloads::{CELLS, Codec, Operation};

    #[test]
    fn rpc_map_prepared_inputs_match_independent_processes() {
        const CHILD_SIZE: &str = "PBRS_RPC_INPUT_TEST_CHILD_SIZE";
        const OUTPUT: &str = "__RPC_COMMON_INPUT__ ";
        let identity = |n| {
            let Inputs::Maps(pair) = Inputs::prepare(Specimen::Maps(n)) else {
                unreachable!()
            };
            // Reconstruct all prepared bytes as an independent check, rather
            // than accepting a matching short fingerprint by itself.
            let wire = crate::workloads::stable_map_wire(pair.prost.encode_to_vec());
            assert_eq!(wire.len(), pair.bytes);
            assert_eq!(
                pair.input_wire_fingerprint,
                crate::workloads::wire_fingerprint(&wire)
            );
            json!({
                "bytes": wire.iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
                "fingerprint": pair.input_wire_fingerprint,
                "length": pair.bytes,
            })
        };
        if let Ok(n) = std::env::var(CHILD_SIZE) {
            println!("{OUTPUT}{}", identity(n.parse().unwrap()));
            return;
        }
        for n in [8, 64, 512] {
            let expected = identity(n);
            for _ in 0..4 {
                let child = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "rpc::tests::rpc_map_prepared_inputs_match_independent_processes",
                        "--nocapture",
                    ])
                    .env(CHILD_SIZE, n.to_string())
                    .output()
                    .unwrap();
                assert!(child.status.success());
                let stdout = String::from_utf8(child.stdout).unwrap();
                let actual: Value = serde_json::from_str(
                    stdout
                        .lines()
                        .find_map(|line| line.strip_prefix(OUTPUT))
                        .unwrap(),
                )
                .unwrap();
                assert_eq!(actual, expected, "map size {n}");
            }
        }
    }

    #[test]
    fn rpc_input_identity_detects_a_same_length_map_value_change() {
        for n in [8, 64, 512] {
            let Inputs::Maps(original) = Inputs::prepare(Specimen::Maps(n)) else {
                unreachable!()
            };
            let mut changed = rpc_maps(n);
            *changed
                .counts
                .get_mut(&format!("count-{:04}", n - 1))
                .unwrap() -= 1;
            let changed = Pair::<native::MapHeavy, _>::prepare(
                changed,
                touch_maps_native,
                touch_maps_prost,
                true,
            );
            changed.assert_equal_wire_work();
            assert_eq!(original.bytes, changed.bytes);
            assert_ne!(
                original.input_wire_fingerprint,
                changed.input_wire_fingerprint
            );
        }
    }

    #[test]
    fn all_64_rpc_specimens_check_full_values_reads_and_equal_wire_work() {
        let mut count = 0;
        for cell in CELLS.iter().filter(|c| {
            matches!(c.codec, Codec::Prost) && matches!(c.operation, Operation::ReadAll)
        }) {
            let report = Inputs::prepare(cell.specimen).report();
            assert_eq!(report["full_decoded_equality"], true);
            assert_eq!(report["equal_wire_work"], true, "{:?}", cell.specimen);
            count += 1;
        }
        assert_eq!(count, 64);
    }

    #[test]
    fn current_inventory_matches_qualified_rpc_fixtures() {
        let expected: Vec<Value> =
            serde_json::from_str(include_str!("../evidence/rpc-inventory-equal-wire.json"))
                .unwrap();
        let actual: Vec<_> = CELLS
            .iter()
            .filter(|c| matches!(c.codec, Codec::Prost) && matches!(c.operation, Operation::ReadAll))
            .map(|cell| {
                json!({
                    "specimen": cell.id.strip_prefix("codec.adoption.prost.").unwrap().strip_suffix(".read_all").unwrap(),
                    "qualification": Inputs::prepare(cell.specimen).report(),
                })
            })
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    #[should_panic(expected = "RPC encoded bytes must agree")]
    fn original_default_map_values_cannot_enter_a_timing_window() {
        let pair = Pair::<native::MapHeavy, _>::prepare(
            maps(8),
            touch_maps_native,
            touch_maps_prost,
            true,
        );
        pair.assert_equal_wire_work();
    }

    #[test]
    fn rpc_maps_keep_cardinality_and_use_nondefault_entries() {
        for n in [8, 64, 512] {
            let map = rpc_maps(n);
            assert_eq!(map.counts.len(), n);
            assert_eq!(map.values.len(), n);
            assert_eq!(map.entities.len(), 8);
            assert!(map.counts.values().all(|value| *value != 0));
            assert!(map.entities.keys().all(|key| *key != 0));
        }
    }

    #[test]
    #[should_panic]
    fn rpc_oracle_rejects_a_corrupted_map_value() {
        let Inputs::Maps(pair) = Inputs::prepare(Specimen::Maps(8)) else {
            unreachable!()
        };
        let mut changed = pair.prost.clone();
        *changed.counts.get_mut("count-0000").unwrap() -= 1;
        pair.validate_prost(&changed);
    }

    #[test]
    #[should_panic]
    fn rpc_oracle_rejects_changes_in_the_last_entity() {
        let Inputs::Entities(pair) = Inputs::prepare(Specimen::Entities(1000)) else {
            unreachable!();
        };
        let mut changed = pair.prost.clone();
        changed.records.last_mut().unwrap().revision += 1;
        pair.validate_prost(&changed);
    }
}
