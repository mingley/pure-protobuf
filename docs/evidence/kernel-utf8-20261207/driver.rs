//! Parse each supplied wire fixture and confirm accepted messages round-trip.
use protobuf::{Parse, Serialize};
use std::io::{self, BufRead};

#[allow(nonstandard_style, unused)]
mod generated;

fn parse_in_both_modes<T: Parse + Serialize>(wire: &[u8]) -> Option<T> {
    let strict = T::parse(wire).ok();
    let partial = T::parse_dont_enforce_required(wire).ok();
    // Required-field enforcement is independent of string validation.
    assert_eq!(
        strict.as_ref().map(|m| m.serialize().unwrap()),
        partial.as_ref().map(|m| m.serialize().unwrap()),
    );
    strict
}

fn mixed_accessors(message: &generated::Mixed, wire: &[u8]) {
    // Each fixture has one LEN field, with both tag and length in one byte.
    let payload = &wire[2..];
    let text: &protobuf::ProtoStr = match wire[0] >> 3 {
        1 => message.strict(),
        2 => message.loose(),
        3 => message.strict_many().get(0).unwrap(),
        4 => message.loose_many().get(0).unwrap(),
        7 => {
            let bytes: &[u8] = message.opaque();
            assert_eq!(bytes, payload);
            return;
        }
        _ => return, // Map inputs enclose key/value wire, not a string payload.
    };
    assert_eq!(text.as_bytes(), payload);
    assert_eq!(text.to_str().is_ok(), std::str::from_utf8(payload).is_ok());
}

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
            "Mixed" => parse_in_both_modes::<generated::Mixed>(&wire).map(|m| {
                mixed_accessors(&m, &wire);
                m.serialize().unwrap()
            }),
            "Uniform" => {
                parse_in_both_modes::<generated::Uniform>(&wire).map(|m| m.serialize().unwrap())
            }
            "AllText" => {
                parse_in_both_modes::<generated::AllText>(&wire).map(|m| m.serialize().unwrap())
            }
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
