// Lifecycle cost of constructing and detaching bytes on the public API.
#[cfg(feature = "count")]
mod count;
mod timing;

use protobuf::ProtoBytes;
use std::hint::black_box;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let len = args[2].parse::<usize>().unwrap();
    let n = args[3].parse::<usize>().unwrap();
    let data = vec![0xab; len];
    let shared = ProtoBytes::from(data.clone());
    let make = || match args[1].as_str() {
        "unique" => ProtoBytes::from(data.clone()),
        "borrowed" => ProtoBytes::from(&data[..]),
        "shared" => shared.clone(),
        "spare" => {
            let mut v = Vec::with_capacity(len + 512);
            v.extend_from_slice(&data);
            ProtoBytes::from(v)
        }
        "slice" => {
            let owner = ProtoBytes::from(vec![0xab; len + 512]);
            ProtoBytes::from(owner.as_shared().slice(257..257 + len))
        }
        _ => unreachable!(),
    };
    let result = make().into_vec();
    assert_eq!(result, data);
    assert_eq!(result.capacity(), len);
    timing::measure(n, || drop(black_box(black_box(make()).into_vec())));
    assert_eq!(shared.as_bytes(), data);
}
