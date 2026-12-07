use protobuf::{ClearAndParse, Parse};
#[allow(nonstandard_style, unused)]
mod cases {
    mod generated {
        include!(env!("GOOGLE_CASES_RS"));
    }
    pub use generated::*;
}

fn entry(key: u8, value: u8) -> [u8; 8] {
    [10, 6, 10, 1, key, 18, 1, value]
}

fn pairs(m: &cases::Headers) -> Vec<(u8, u8)> {
    let mut v = m
        .h()
        .iter()
        .map(|(k, v)| (k.as_bytes()[0], v.as_bytes()[0]))
        .collect::<Vec<_>>();
    v.sort_unstable();
    v
}

fn main() {
    let mut msg = cases::Headers::new();
    let mut wire = Vec::new();
    for (k, v) in [(b'a', 1), (b'b', 2), (b'a', 3)] {
        wire.extend(entry(k, v));
    }
    wire.push(128); // incomplete following wire tag
    assert!(msg.merge_from_bytes(&wire).is_err());
    assert_eq!(pairs(&msg), [(b'a', 3), (b'b', 2)]);
    msg.merge_from_bytes(&entry(b'a', 4)).unwrap();
    assert_eq!(pairs(&msg), [(b'a', 4), (b'b', 2)]);
    assert!(cases::Headers::parse(&wire).is_err());
}
