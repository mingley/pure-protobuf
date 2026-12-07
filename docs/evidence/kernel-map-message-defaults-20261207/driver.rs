use protobuf::{ClearAndParse, Parse, Serialize};
use std::io::{self, BufRead};

#[allow(nonstandard_style, unused)]
mod generated;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn report<T: Serialize>(message: &T, maps: generated::MapsView, field: u8, key: i32, deep: bool) {
    let value = match field {
        5 => maps.children().get(key).map(|child| child.value()),
        6 => maps.required_children().get(key).map(|child| child.value()),
        _ => panic!("unknown message map"),
    };
    let lookup = value.map_or_else(|| "absent".to_owned(), |v| format!("value={v}"));
    let wire = match message.serialize() {
        Err(_) => "encode-error".to_owned(),
        Ok(bytes) if deep => format!("len={}", bytes.len()),
        Ok(bytes) => hex(&bytes),
    };
    println!("{lookup} {wire}");
}

fn check_required_map_state() {
    // Field 6 contains the map; field 2 in each entry contains its value.
    // The required child field is number 1, the optional extra is number 2.
    let key = [8, 7];
    let omitted = &key[..];
    let extra = &[8, 7, 18, 2, 16, 4][..];
    let complete = &[8, 7, 18, 2, 8, 3][..];
    let unknown_extra = &[8, 7, 18, 2, 16, 4, 24, 1][..];
    let split = &[8, 7, 18, 2, 16, 4, 18, 2, 8, 3][..];
    let complete_first = &[8, 7, 18, 2, 8, 3, 18, 2, 16, 4][..];
    for (entries, strict_ok, expected_extra) in [
        (vec![omitted, complete], false, 0),
        (vec![extra, complete], false, 0),
        (vec![split], false, 4),
        (vec![unknown_extra, complete], false, 0),
        (vec![complete_first], true, 4),
    ] {
        let mut wire = Vec::new();
        for entry in entries {
            wire.extend([50, u8::try_from(entry.len()).unwrap()]);
            wire.extend_from_slice(entry);
        }
        let mut message = generated::Maps::new();
        for enforce in [true, false] {
            let status = if enforce {
                message.clear_and_parse(&wire)
            } else {
                message.clear_and_parse_dont_enforce_required(&wire)
            };
            assert_eq!(status.is_ok(), !enforce || strict_ok);
            let value = message.required_children().get(7).unwrap();
            assert_eq!((value.value(), value.extra()), (3, expected_extra));
        }
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--required-map-state") {
        check_required_map_state();
        return;
    }
    let full_wire = std::env::args().nth(1).as_deref() == Some("--full-wire");
    for line in io::stdin().lock().lines() {
        let row = line.unwrap();
        let mut fields = row.split_whitespace();
        let number = fields.next().unwrap().parse().unwrap();
        let key = fields.next().unwrap().parse().unwrap();
        let enforce = fields.next().unwrap() == "1";
        let layers: usize = fields.next().unwrap().parse().unwrap();
        let encoded = fields.next().unwrap();
        let wire: Vec<u8> = (0..encoded.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16).unwrap())
            .collect();
        if layers == 0 {
            let parsed = if enforce {
                generated::Maps::parse(&wire)
            } else {
                generated::Maps::parse_dont_enforce_required(&wire)
            };
            match parsed {
                Ok(m) => report(&m, m.as_view(), number, key, false),
                Err(_) => println!("ERR"),
            }
        } else {
            let parsed = if enforce {
                generated::Layer::parse(&wire)
            } else {
                generated::Layer::parse_dont_enforce_required(&wire)
            };
            match parsed {
                Ok(m) => {
                    let mut view = m.as_view();
                    for _ in 1..layers {
                        view = view.next();
                    }
                    report(&m, view.maps(), number, key, !full_wire);
                }
                Err(_) => println!("ERR"),
            }
        }
    }
}
