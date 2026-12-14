use pbrs::rt::Bytes;

fn measure<T>(f: impl FnOnce() -> T) -> (T, u64, u64) {
    count::start();
    let result = black_box(f());
    let (calls, bytes) = count::stop();
    (result, calls, bytes)
}

#[allow(clippy::too_many_arguments)]
fn trace<M: Clone>(
    case: &str,
    parse: impl Fn() -> M,
    read: impl Fn(&M) -> i64,
    push: impl Fn(&mut M),
    serialize: impl Fn(&M) -> Vec<u8>,
    expected: &[i32],
    canonical: &[u8],
    edited: &[u8],
) {
    let (message, pc, pb) = measure(parse);
    let (sum, fc, fb) = measure(|| read(black_box(&message)));
    let (again, sc, sb) = measure(|| read(black_box(&message)));
    let (mut copy, cc, cb) = measure(|| message.clone());
    let (_, ec, eb) = measure(|| push(black_box(&mut copy)));
    let (wire, wc, wb) = measure(|| serialize(&message));
    assert_eq!(sum, expected.iter().copied().map(i64::from).sum::<i64>());
    assert_eq!(again, sum);
    assert_eq!(read(&copy), sum + 99);
    assert_eq!(serialize(&copy), edited);
    assert_eq!(wire, canonical);
    assert_eq!(read(&message), sum);
    println!("{case},{pc},{pb},{fc},{fb},{sc},{sb},{cc},{cb},{ec},{eb},{wc},{wb}");
}

fn main() {
    println!(
        "message,input,owner,peer,parse_calls,parse_bytes,first_calls,first_bytes,again_calls,again_bytes,clone_calls,clone_bytes,append_calls,append_bytes,write_calls,write_bytes"
    );
    eprintln!(
        "Rpc32 {}, Ids32 {}, PackedI32 {}, Prost Rpc32 {}, Prost Ids32 {}",
        size_of::<p::Rpc32>(),
        size_of::<p::Ids32>(),
        size_of::<pbrs::rt::PackedI32>(),
        size_of::<r::Rpc32>(),
        size_of::<r::Ids32>()
    );
    macro_rules! probe {
        ($ty:ident, $tag:literal) => {
            for (name, payload, ids) in [
                ("empty", &[][..], &[][..]),
                ("one", &[1], &[1]),
                ("upper", &[127], &[127]),
                ("zero", &[0], &[0]),
                ("wide", &[0xac, 2], &[300]),
                ("overlong", &[0x81, 0], &[1]),
                ("pair", &[1, 2], &[1, 2]),
                ("four", &[1, 2, 3, 4], &[1, 2, 3, 4]),
            ] {
                let mut fixture = r::$ty {
                    ids: ids.to_vec(),
                    ..Default::default()
                };
                let canonical = fixture.encode_to_vec();
                fixture.ids.push(99);
                let edited = fixture.encode_to_vec();
                let mut wire = vec![$tag, payload.len() as u8];
                wire.extend_from_slice(payload);
                let input = Bytes::from(wire);
                let owner = input.clone();
                for shared in [false, true] {
                    let mode = if shared { "shared" } else { "slice" };
                    let label = format!("{},{name},{mode}", stringify!($ty));
                    trace(
                        &format!("{label},pbrs"),
                        || {
                            if shared {
                                p::$ty::parse_bytes(black_box(input.clone())).unwrap()
                            } else {
                                p::$ty::parse(black_box(input.as_ref())).unwrap()
                            }
                        },
                        |m| m.ids().iter().map(i64::from).sum(),
                        |m| m.ids_mut().push(99),
                        |m| m.serialize().unwrap(),
                        ids,
                        &canonical,
                        &edited,
                    );
                    trace(
                        &format!("{label},prost"),
                        || {
                            if shared {
                                r::$ty::decode(black_box(input.clone())).unwrap()
                            } else {
                                r::$ty::decode(black_box(input.as_ref())).unwrap()
                            }
                        },
                        |m| m.ids.iter().copied().map(i64::from).sum(),
                        |m| m.ids.push(99),
                        |m| m.encode_to_vec(),
                        ids,
                        &canonical,
                        &edited,
                    );
                }
                drop(owner);
            }
        };
    }
    probe!(Rpc32, 0x32);
    probe!(Ids32, 0x0a);
}
