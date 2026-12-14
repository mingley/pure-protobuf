use pbrs::ClearAndParse;
use pbrs::rt::{Bytes, encode_len_field};

fn fixture(mode: &str, n: usize) -> Bytes {
    let mut wire = Vec::new();
    let number = if mode.contains("high") { 48 } else { 1 };
    if mode.ends_with("before") {
        encode_len_field(&mut wire, 9, &[9; 4096]);
    }
    let second = if mode.ends_with("split") {
        n
    } else if mode.ends_with("plusone") {
        1
    } else if mode.ends_with("double") {
        2 * n
    } else {
        0
    };
    for i in 0..n + second {
        if i == n {
            encode_len_field(&mut wire, 9, &[9; 4096]);
        }
        let seq = if mode.contains("empty") {
            0
        } else {
            (i % 127 + 1) as u32
        };
        let width = if mode.contains("vary") {
            [0, 3, 128, 1][i % 4]
        } else {
            0
        };
        let kid = r::Kid {
            seq,
            note: "x".repeat(width),
        };
        encode_len_field(&mut wire, number, &kid.encode_to_vec());
    }
    if mode.ends_with("after") {
        encode_len_field(&mut wire, 9, &[9; 4096]);
    }
    wire.into()
}
