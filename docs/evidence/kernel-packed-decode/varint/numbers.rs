use protobuf::{ClearAndParse, Parse, Serialize};

#[allow(nonstandard_style, unused)]
mod generated {
    include!("numbers.u.pb.rs");
}
use generated::*;

fn frame(field: u8, body: &[u8]) -> Vec<u8> {
    assert!(body.len() < 128);
    let mut bytes = vec![field * 8 + 2, body.len() as u8];
    bytes.extend_from_slice(body);
    bytes
}

fn main() {
    let wide = [255, 255, 255, 255, 255, 255, 255, 255, 255, 1];
    let short = [255, 255, 255, 255, 15];
    for (index, bytes) in [
        &wide[..],
        &wide[..],
        &short[..],
        &wide[..],
        &short[..],
        &wide[..],
        &[1],
    ]
    .into_iter()
    .enumerate()
    {
        let field = index as u8 + 1;
        let wire = frame(field, bytes);
        let parsed = Numbers::parse(&wire).unwrap();
        match field {
            1 => assert_eq!(parsed.ints().get(0), Some(-1)),
            2 => assert_eq!(parsed.longs().get(0), Some(-1)),
            3 => assert_eq!(parsed.words().get(0), Some(u32::MAX)),
            4 => assert_eq!(parsed.wides().get(0), Some(u64::MAX)),
            5 => assert_eq!(parsed.zig32().get(0), Some(i32::MIN)),
            6 => assert_eq!(parsed.zig64().get(0), Some(i64::MIN)),
            7 => assert_eq!(parsed.flags().get(0), Some(true)),
            _ => unreachable!(),
        }
        assert_eq!(parsed.serialize().unwrap(), wire);
        for tail in [&[128][..], &[255; 10]] {
            let bad = frame(field, &[bytes, tail].concat());
            assert!(Numbers::parse(&bad).is_err());
            let mut n = Numbers::default();
            assert!(n.merge_from_bytes_dont_enforce_required(&bad).is_err());
            assert_eq!(n.serialize().unwrap(), wire);
        }
    }
    let flags = Numbers::parse(&frame(7, &[128, 0, 128, 1])).unwrap();
    assert_eq!(flags.serialize().unwrap(), frame(7, &[0, 1]));
}
