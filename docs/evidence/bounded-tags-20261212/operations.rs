use pbrs::gencode::TestAllTypesProto3 as Message;
use pbrs::{Parse, Serialize};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args[1], "pbrs");
    let n = args[3].parse::<usize>().unwrap();
    let iters = args[4].parse::<u64>().unwrap();
    match args[2].as_str() {
        "key" => {
            let number = match n {
                1 => 1,
                2 => 76,
                5 => 536_870_911,
                _ => unreachable!(),
            };
            let mut bytes = Vec::new();
            pbrs::rt::encode_tag(&mut bytes, number, 0);
            assert_eq!(bytes.len(), n);
            assert_eq!(pbrs::rt::decode_tag(&bytes, &mut 0).unwrap(), (number, 0));
            measure(iters, || {
                let mut pos = 0;
                let value = pbrs::rt::decode_tag(black_box(bytes.as_slice()), &mut pos).unwrap();
                (pos, value)
            });
        }
        "scalar" => {
            let data = [8, 7];
            let m = Message::parse(&data).unwrap();
            assert_eq!(m.optional_int32(), 7);
            assert_eq!(m.serialize().unwrap(), data);
            measure(iters, || {
                Message::parse(black_box(data.as_slice()))
                    .unwrap()
                    .optional_int32()
            });
        }
        layout @ ("packed" | "unpacked") => {
            let mut declared = Message::new();
            declared.set_packed_int64(0..n as i64);
            let canonical = declared.serialize().unwrap();
            let data = if layout == "packed" {
                canonical.clone()
            } else {
                let mut bytes = Vec::new();
                for i in 0..n {
                    pbrs::rt::encode_tag(&mut bytes, 76, 0);
                    pbrs::rt::encode_varint(&mut bytes, i as u64);
                }
                bytes
            };
            let parsed = Message::parse(&data).unwrap();
            assert_eq!(
                parsed.packed_int64().iter().collect::<Vec<_>>(),
                (0..n as i64).collect::<Vec<_>>()
            );
            assert_eq!(parsed.serialize().unwrap(), canonical);
            measure(iters, || {
                let m = Message::parse(black_box(data.as_slice())).unwrap();
                m.packed_int64().iter().sum::<i64>()
            });
        }
        _ => unreachable!(),
    }
}
