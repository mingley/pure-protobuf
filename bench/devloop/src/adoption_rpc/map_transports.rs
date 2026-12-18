//! Compare transports at one codec on the original default-valued maps.
//! This diagnostic never enters the cross-codec adoption matrix.

use super::{BenchMessage, Codec, Run, STREAM_REPLIES, run_typed};
use pbrs_adoption_corpus::rpc::original_map_pair;
use serde_json::{Value, json};

pub(crate) fn compare(iters: u64) -> Value {
    let warmup = if iters == 0 { 0 } else { 100 };
    let mut rows = Vec::new();
    for entries in [8, 64, 512] {
        let pair = original_map_pair(entries);
        let prost = pbrs_grpc::codec::prost::Message(pair.prost.clone());
        for streaming in [false, true] {
            for codec in [Codec::Pbrs, Codec::Prost] {
                let (bytes, samples) = match codec {
                    Codec::Pbrs => (
                        pair.native_bytes,
                        endpoints(&pair.native, pair.checksum, streaming, warmup, iters, |m| {
                            pair.validate_native(m)
                        }),
                    ),
                    Codec::Prost => (
                        pair.bytes,
                        endpoints(&prost, pair.checksum, streaming, warmup, iters, |m| {
                            pair.validate_prost(&m.0)
                        }),
                    ),
                };
                rows.push(json!({
                    "specimen": format!("maps.n{entries}"),
                    "codec": codec.name(),
                    "shape": if streaming { "server_stream" } else { "unary" },
                    "responses": if streaming { STREAM_REPLIES } else { 1 },
                    "input_wire_fingerprint": pair.input_wire_fingerprint,
                    "input_wire_bytes": pair.bytes,
                    "request_bytes": bytes,
                    "response_bytes_per_message": bytes,
                    "checksum": pair.checksum,
                    "samples": samples,
                }));
            }
        }
    }
    json!({
        "fixture": "original_default_maps",
        "comparison": "same_codec_transports",
        "warmup": warmup,
        "iterations_per_sample": iters,
        "rows": rows,
    })
}

/// Both transports receive clones of one fully read template and use the
/// same response oracle. Drop each runtime before arming the next window.
fn endpoints<M: BenchMessage>(
    message: &M,
    checksum: u64,
    streaming: bool,
    warmup: u64,
    measured: u64,
    validate: impl Fn(&M),
) -> Value {
    let run = |tonic| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("map transport runtime");
        runtime.block_on(run_typed(
            Run {
                tonic,
                streaming,
                warmup,
                measured,
            },
            message.clone(),
            checksum,
            &validate,
            |allocs, bytes, wall| {
                json!({
                    "transport": if tonic { "tonic" } else { "native" },
                    "allocs": allocs,
                    "alloc_bytes": bytes,
                    "wall_ns": wall.as_nanos() as u64,
                })
            },
        ))
    };
    let native = run(false);
    let tonic = run(true);
    if measured == 0 {
        return Value::Null;
    }
    // Reverse the order on the second pass.
    Value::Array(vec![native, tonic, run(true), run(false)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_map_transports_keep_the_frozen_inputs_and_each_codec_length() {
        let inventory: Vec<Value> =
            serde_json::from_str(include_str!("../../adoption/evidence/rpc-inventory.json"))
                .unwrap();
        let report = compare(0);
        let rows = report["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 12);
        for n in [8, 64, 512] {
            let id = format!("maps.n{n}");
            let original = inventory
                .iter()
                .find(|item| item["specimen"] == id)
                .unwrap();
            let expected = &original["qualification"];
            assert_eq!(expected["equal_wire_work"], false);
            let fingerprint = original_map_pair(n).input_wire_fingerprint;
            for (shape, replies) in [("unary", 1), ("server_stream", 4)] {
                for (codec, length) in
                    [("pbrs", "native_request_bytes"), ("prost", "request_bytes")]
                {
                    let row = rows
                        .iter()
                        .find(|row| {
                            row["specimen"] == id && row["shape"] == shape && row["codec"] == codec
                        })
                        .unwrap();
                    assert_eq!(row["responses"], replies);
                    assert_eq!(row["checksum"], expected["request_read_checksum"]);
                    assert_eq!(row["input_wire_bytes"], expected["request_bytes"]);
                    assert_eq!(row["input_wire_fingerprint"], fingerprint);
                    assert_eq!(row["request_bytes"], expected[length]);
                    assert_eq!(row["response_bytes_per_message"], expected[length]);
                    assert!(row["samples"].is_null());
                }
            }
        }
    }

    #[test]
    fn measured_transports_run_in_both_orders() {
        let pair = original_map_pair(8);
        let samples = endpoints(&pair.native, pair.checksum, false, 0, 1, |m| {
            pair.validate_native(m)
        });
        let order: Vec<_> = samples
            .as_array()
            .unwrap()
            .iter()
            .map(|sample| sample["transport"].as_str().unwrap())
            .collect();
        assert_eq!(order, ["native", "tonic", "tonic", "native"]);
    }
}
