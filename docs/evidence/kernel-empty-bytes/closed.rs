use protobuf::{ClearAndParse, Parse, Serialize};

#[allow(nonstandard_style, unused)]
mod generated {
    include!("closed.u.pb.rs");
}
use generated::*;

fn main() {
    // Known values stay in order. Unknown numbers leave the packed array
    // and retain their original varints as expanded unknown fields.
    let wire = [10, 8, 1, 42, 0, 170, 128, 128, 128, 16];
    let expected = [10, 2, 1, 0, 8, 42, 8, 170, 128, 128, 128, 16];
    let parsed = Palette::parse(&wire).unwrap();
    assert_eq!(parsed.shades().len(), 2);
    assert_eq!(parsed.serialize().unwrap(), expected);
    let mut broken = wire.to_vec();
    broken[1] += 1;
    broken.push(128);
    let mut message = Palette::default();
    assert!(message.merge_from_bytes(&broken).is_err());
    assert_eq!(message.serialize().unwrap(), expected);
}
