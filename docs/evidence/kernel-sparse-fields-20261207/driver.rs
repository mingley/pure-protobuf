use protobuf::{Parse, Serialize};
use std::io::{self, BufRead};
#[allow(nonstandard_style, unused)]
mod generated;

macro_rules! inspect {
    ($message:expr, $fields:expr, $(($n:literal, $get:ident, $has:ident, $set:ident)),+) => {{
        let mut message = $message;
        for (number,value) in $fields {
            match number {
                $($n => message.$set(value),)+
                n => panic!("unknown setter {n}"),
            }
        }
        let mut result = String::new();
        $(if message.$has() {
            result.push_str(&format!("{}={},", $n, message.$get()));
        })+
        result.push(' ');
        for byte in message.serialize().unwrap() { result.push_str(&format!("{byte:02x}")); }
        result
    }};
}
fn main() {
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut words = line.split_ascii_whitespace();
        let schema = words.next().unwrap();
        let hex = words.next().unwrap();
        let wire: Vec<u8> = if hex == "-" {
            vec![]
        } else {
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect()
        };
        let pairs: Vec<(i32, i32)> = words
            .map(|f| {
                let (n, v) = f.split_once('=').unwrap();
                (n.parse().unwrap(), v.parse().unwrap())
            })
            .collect();
        // Sparse has a required id, supplied on each public parse/serialize case.
        let result = match schema {
            "Sparse" => inspect!(
                generated::Sparse::parse(&wire).unwrap(),
                pairs,
                (1, id, has_id, set_id),
                (64, near, has_near, set_near),
                (4095, far, has_far, set_far)
            ),
            "Gaps" => inspect!(
                generated::Gaps::parse(&wire).unwrap(),
                pairs,
                (1, first, has_first, set_first),
                (31, before, has_before, set_before),
                (62, at, has_at, set_at),
                (94, after, has_after, set_after),
                (157, multiple, has_multiple, set_multiple),
                (1180, longer, has_longer, set_longer),
                (1181, x, has_x, set_x),
                (1212, y, has_y, set_y),
                (1213, p, has_p, set_p),
                (1244, q, has_q, set_q),
                (536870911, high, has_high, set_high)
            ),
            _ => panic!("unknown schema {schema}"),
        };
        println!("{result}");
    }
}
