use protobuf::{Parse, Serialize};
use std::io::{self, BufRead};

#[allow(nonstandard_style, unused)]
mod generated;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn main() {
    for row in io::stdin().lock().lines() {
        let row = row.unwrap();
        let mut cells = row.split_whitespace();
        let number: u32 = cells.next().unwrap().parse().unwrap();
        let key: i32 = cells.next().unwrap().parse().unwrap();
        let enforce: u8 = cells.next().unwrap().parse().unwrap();
        let input = cells.next().unwrap();
        let wire: Vec<u8> = (0..input.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&input[i..i + 2], 16).unwrap())
            .collect();
        let message = if enforce != 0 {
            generated::Maps::parse(&wire)
        } else {
            generated::Maps::parse_dont_enforce_required(&wire)
        };
        let Ok(message) = message else {
            println!("ERR");
            continue;
        };
        let value = match number {
            1 => message.ints().get(key).map(|v| v.to_string()),
            2 => message.bools().get(key).map(|v| u8::from(v).to_string()),
            3 => message.strs().get(key).map(|s| hex(s.as_bytes())),
            4 => message.blobs().get(key).map(hex),
            5 => message.children().get(key).map(|c| c.value().to_string()),
            6 => message
                .required_children()
                .get(key)
                .map(|c| c.value().to_string()),
            7 => message.flags().get(key).map(|v| i32::from(v).to_string()),
            _ => panic!("unexpected map number"),
        };
        let outcome = value.map_or_else(|| "absent".to_owned(), |v| format!("value={v}"));
        let wire = message.serialize();
        println!("{outcome} {}", hex(&wire.unwrap()));
    }
}
