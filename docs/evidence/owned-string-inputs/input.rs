use std::borrow::Cow;

#[inline(never)]
fn transfer_window(op: &mut dyn FnMut()) {
    op();
}

fn convert<T: pbrs::IntoProxied<pbrs::ProtoString> + Into<String> + AsRef<str>>(
    expected: &str,
    pbrs: bool,
    make: impl Fn() -> T,
    batch: usize,
    rounds: usize,
) {
    // Validate both public setters outside the measured window.
    let mut a = p::Name::new();
    let input = make();
    let source = input.as_ref().as_ptr();
    a.set_name(input);
    let b = r::Name {
        name: make().into(),
    };
    let wire = a.serialize().unwrap();
    assert_eq!(a.name().as_bytes(), expected.as_bytes());
    assert_eq!(b.name, expected);
    assert_eq!(wire, b.encode_to_vec());
    assert_eq!(r::Name::decode(wire.as_slice()).unwrap().name, expected);
    assert_eq!(
        p::Name::parse(&wire).unwrap().name().as_bytes(),
        expected.as_bytes()
    );
    let reused = !expected.is_empty() && source == a.name().as_bytes().as_ptr();

    let mut inputs = Vec::with_capacity(batch);
    let mut cpu = 0;
    let mut wall = 0;
    #[cfg(feature = "allocations")]
    let (mut requests, mut bytes) = (0, 0);
    #[cfg(not(feature = "allocations"))]
    let (requests, bytes) = (0, 0);
    for round in 0..=rounds {
        inputs.extend((0..batch).map(|_| make()));
        let mut work = || {
            if pbrs {
                for input in inputs.drain(..) {
                    let mut name = p::Name::new();
                    name.set_name(black_box(input));
                    black_box(black_box(&name).name().as_bytes());
                }
            } else {
                for input in inputs.drain(..) {
                    let name = r::Name {
                        name: black_box(input).into(),
                    };
                    black_box(black_box(&name).name.as_bytes());
                }
            }
        };
        if round == 0 {
            work();
            continue;
        }
        let t = std::time::Instant::now();
        let start = cpu_ns();
        #[cfg(feature = "allocations")]
        count::start();
        transfer_window(&mut work);
        #[cfg(feature = "allocations")]
        {
            let (r, b) = count::stop();
            requests += r;
            bytes += b;
        }
        cpu += cpu_ns() - start;
        wall += t.elapsed().as_nanos();
    }
    println!("{cpu} {wall} {requests} {bytes} {}", u8::from(reused));
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let pbrs = match args[1].as_str() {
        "pbrs" => true,
        "prost" => false,
        _ => panic!("unknown library"),
    };
    let len: usize = args[3].parse().unwrap();
    let batch = args[4].parse().unwrap();
    let rounds = args[5].parse().unwrap();
    let expected = "x".repeat(len);
    let text = expected.as_str();
    match args[2].as_str() {
        "boxed" => convert(text, pbrs, || Box::<str>::from(text), batch, rounds),
        "string" => convert(text, pbrs, || text.to_owned(), batch, rounds),
        "borrowed" => convert(text, pbrs, || Cow::Borrowed(text), batch, rounds),
        "owned" | "spare" => {
            let spare = args[2] == "spare";
            convert(
                text,
                pbrs,
                || {
                    let mut s = String::with_capacity(if spare { 2 * len + 64 } else { len });
                    s.push_str(text);
                    assert_eq!(s.capacity() > s.len(), spare);
                    Cow::<str>::Owned(s)
                },
                batch,
                rounds,
            );
        }
        _ => panic!("unknown input"),
    }
}
