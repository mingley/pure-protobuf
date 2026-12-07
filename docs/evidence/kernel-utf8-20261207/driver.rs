//! Parse each supplied wire fixture and confirm accepted messages round-trip.
use protobuf::{Parse, Serialize};
use std::io::{self, BufRead};

#[allow(nonstandard_style, unused)]
mod generated;

fn main() {
    for line in io::stdin().lock().lines() {
        let line = line.expect("read fixture");
        let (message, hex) = line.split_once(' ').expect("message name and hex payload");
        assert_eq!(hex.len() % 2, 0, "odd number of hex digits");
        let wire: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("invalid hex digit"))
            .collect();
        let encoded = match message {
            "Mixed" => generated::Mixed::parse(&wire)
                .ok()
                .map(|m| m.serialize().unwrap()),
            "Uniform" => generated::Uniform::parse(&wire)
                .ok()
                .map(|m| m.serialize().unwrap()),
            "AllText" => generated::AllText::parse(&wire)
                .ok()
                .map(|m| m.serialize().unwrap()),
            _ => panic!("unknown message type {message}"),
        };
        if let Some(encoded) = encoded {
            assert_eq!(&encoded[..], &wire, "{message} {hex} round-trip");
            println!("OK");
        } else {
            println!("ERR");
        }
    }
}
