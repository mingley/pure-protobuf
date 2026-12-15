// Count the runtime's private wire copies through the generated SX consumer.
use pbrs::{
    Parse, Serialize,
    copy_counts::{copy_counts, reset_copy_counts},
    rt::Bytes,
};
use prost::Message;
use std::{env, fs, path::PathBuf};
#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!(concat!(env!("OUT_DIR"), "/pbrs/bench.rs"));
}
#[allow(dead_code, unused, clippy::all)]
mod peer {
    include!(concat!(env!("OUT_DIR"), "/prost/bench.rs"));
}

fn measure(name: &str, data: &[u8]) {
    let reference = peer::Large::decode(data).unwrap().encode_to_vec();
    for source in ["slice", "shared"] {
        let owner = Bytes::copy_from_slice(data);
        reset_copy_counts();
        let message = if source == "shared" {
            native::Large::parse_bytes(owner).unwrap()
        } else {
            native::Large::parse(data).unwrap()
        };
        let copies = copy_counts();
        let mut encoded = Vec::new();
        message.encode(&mut encoded).unwrap();
        assert_eq!(encoded, reference);
        println!(
            "{name} {source} {} {} {}",
            data.len(),
            copies.wire_calls,
            copies.wire_bytes
        );
    }
}

fn main() {
    let data =
        fs::read(PathBuf::from(env::var_os("SX_GRPC_DIR").unwrap()).join("codec/data/large.pb"))
            .unwrap();
    measure("sx", &data);
    let mut m = peer::Large::decode(&data[..]).unwrap();
    assert_eq!(m.encode_to_vec(), data);
    let blob = std::mem::take(&mut m.blob);
    let rest = m.encode_to_vec();
    measure("absent", &rest);
    let mut first = peer::Large {
        blob: blob.clone(),
        ..Default::default()
    }
    .encode_to_vec();
    first.extend_from_slice(&rest);
    measure("first", &first);
    first.extend_from_slice(&data[rest.len()..]);
    measure("twice", &first);
    for len in [4095, 4096, 4097] {
        m.blob = blob[..len].to_vec();
        measure(&format!("last-{len}"), &m.encode_to_vec());
    }
    // The final blob's three-byte header follows empty two-byte records.
    // A header with one nondefault scalar shifts the prefix by five.
    for prefix in [4095, 4096, 4097] {
        let mut x = peer::Large::default();
        if prefix % 2 == 0 {
            x.header = Some(peer::Small {
                code: 128,
                ..Default::default()
            });
        }
        x.records
            .resize_with((prefix - x.encoded_len() - 3) / 2, Default::default);
        x.blob = blob[..4097].to_vec();
        assert_eq!(x.encoded_len() - x.blob.len(), prefix);
        measure(&format!("prefix-{prefix}"), &x.encode_to_vec());
    }
}
