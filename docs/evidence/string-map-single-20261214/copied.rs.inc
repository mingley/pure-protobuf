// Run as a standalone codec_benchmark integration test with pbrs/copy-counts.
use pbrs::copy_counts::{copy_counts, reset_copy_counts};
use pbrs::{Parse, Serialize};
use prost::Message;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!(concat!(env!("OUT_DIR"), "/pbrs/codec_cases.rs"));
}
#[allow(dead_code, clippy::all)]
mod peer {
    include!(concat!(env!("OUT_DIR"), "/prost/cases.rs"));
}

#[test]
fn header_emissions() {
    for n in [1, 2] {
        for len in [5, 127, 128, 16_384] {
            let wire = peer::Rpc {
                headers: (0..n)
                    .map(|i| (format!("k{i:02}"), "x".repeat(len)))
                    .collect(),
                ..Default::default()
            }
            .encode_to_vec();
            let msg = native::Rpc::parse(&wire).unwrap();
            let mut out = msg.serialize().unwrap();
            out.clear();
            reset_copy_counts();
            msg.encode(&mut out).unwrap();
            let c = copy_counts();
            assert!(c.emit_calls > 0, "enable pbrs/copy-counts");
            assert_eq!(out, wire);
            println!(
                "emissions {n} {len} {} {} {}",
                out.len(),
                c.emit_calls,
                c.emit_bytes
            );
        }
    }
}
