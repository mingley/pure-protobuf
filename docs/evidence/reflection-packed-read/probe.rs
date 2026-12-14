// Public, owned DynamicMessage decoders. pool_paths.rs supplies the Linux CPU clock.
use pbrs::{DescriptorPool, DynamicMessage, Serialize, Value};
use prost::Message;
use prost_reflect::{DescriptorPool as PeerPool, DynamicMessage as Peer, Value as Other};
use std::{fs, hint::black_box, sync::Arc};
#[cfg(feature = "measure-alloc")]
mod meter;

fn compare(a: &Value, b: &Other) {
    match (a, b) {
        (Value::Int32(x), Other::I32(y)) => assert_eq!(x, y),
        (Value::Int64(x), Other::I64(y)) => assert_eq!(x, y),
        (Value::Uint32(x), Other::U32(y)) => assert_eq!(x, y),
        (Value::Double(x), Other::F64(y)) => assert_eq!(x.to_bits(), y.to_bits()),
        (Value::Bool(x), Other::Bool(y)) => assert_eq!(x, y),
        (Value::String(x), Other::String(y)) => assert_eq!(x.as_bytes(), y.as_bytes()),
        (Value::Message(x), Other::Message(y)) => check_fields(x, y),
        _ => panic!("different values {a:?} and {b:?}"),
    }
}

fn check_fields(a: &DynamicMessage, b: &Peer) {
    for number in 1..=6 {
        let left = a.get_repeated(number).unwrap_or_default();
        let right = b.get_field_by_number(number).unwrap();
        let items = right.as_list().unwrap();
        assert_eq!(left.len(), items.len());
        for (x, y) in left.iter().zip(items) {
            compare(x, y);
        }
    }
    for number in 7..=9 {
        let x = a.get_singular(number);
        assert_eq!(x.is_some(), b.has_field_by_number(number));
        if let Some(x) = x {
            compare(x, &b.get_field_by_number(number).unwrap());
        }
    }
}

// Callgrind dumps around this exact symbol. Both closures drop the owned result.
#[inline(never)]
fn batch(n: usize, action: &mut dyn FnMut()) {
    for _ in 0..n {
        action();
    }
}

fn measure(mode: &str, key: &str, size: usize, mut action: impl FnMut()) {
    for _ in 0..64 {
        action();
    }
    #[cfg(feature = "measure-alloc")]
    {
        assert_eq!(mode, "alloc");
        let (calls, bytes, returned) = meter::batch(|| batch(128, &mut action));
        assert_eq!(bytes, returned);
        assert_eq!((calls % 128, bytes % 128), (0, 0));
        println!("{key} {size} {} {}", calls / 128, bytes / 128);
    }
    #[cfg(not(feature = "measure-alloc"))]
    match mode {
        "cost" => {
            batch(256, &mut action);
            println!("{key} {size}");
        }
        "time" => {
            use std::time::Instant;
            let n = (2_000_000 / (size + 16)).clamp(1500, 80_000);
            let start = Instant::now();
            let cpu = clock();
            batch(n, &mut action);
            let cpu = clock() - cpu;
            let wall = start.elapsed().as_nanos();
            let mut times = Vec::with_capacity(4096);
            for _ in 0..4096 {
                let t = Instant::now();
                action();
                times.push(t.elapsed().as_nanos());
            }
            times.sort_unstable();
            println!(
                "{key} {size} {n} {cpu} {wall} {} {}",
                times[2047], times[4055]
            );
        }
        _ => panic!("invalid mode"),
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let fds = fs::read("cases.fds").unwrap();
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&fds).unwrap());
    let desc = pool.get_message("study.Samples").unwrap();
    let other = PeerPool::decode(fds.as_slice())
        .unwrap()
        .get_message_by_name("study.Samples")
        .unwrap();
    let native =
        |bytes: &[u8]| DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), bytes);
    let mode = args[1].as_str();
    if mode == "check" {
        println!("Value sizes {} {}", size_of::<Value>(), size_of::<Other>());
    }
    for key in &args[3..] {
        if mode == "check" && key.ends_with(".bad") {
            let wire = fs::read(key).unwrap();
            assert!(native(&wire).is_err(), "pbrs accepted {key}");
            assert!(
                Peer::decode(other.clone(), wire.as_slice()).is_err(),
                "peer accepted {key}"
            );
            continue;
        }
        let mut wire = fs::read(format!("{key}.bin")).unwrap();
        if mode == "check" {
            let expected = fs::read(format!("{key}.expected")).unwrap();
            let mut cursor = wire.as_slice();
            let a = native(&wire).unwrap();
            let b = Peer::decode(other.clone(), &mut cursor).unwrap();
            assert!(cursor.is_empty());
            check_fields(&a, &b);
            assert_eq!(a.serialize().unwrap(), expected, "{key}");
            assert_eq!(b.encode_to_vec(), expected, "{key}");
            // pbrs accepts a whole slice without exposing its cursor.
            wire.extend_from_slice(&[0x38, 42]);
            let a = native(&wire).unwrap();
            assert_eq!(a.get_singular(7), Some(&Value::Int32(42)));
            check_fields(&a, &Peer::decode(other.clone(), wire.as_slice()).unwrap());
            continue;
        }
        let bytes = wire.as_slice();
        match args[2].as_str() {
            "pbrs" => measure(mode, key, bytes.len(), || {
                drop(black_box(native(black_box(bytes)).unwrap()));
            }),
            "reflect" => measure(mode, key, bytes.len(), || {
                drop(black_box(
                    Peer::decode(other.clone(), black_box(bytes)).unwrap(),
                ));
            }),
            _ => panic!("invalid reader"),
        }
    }
}
