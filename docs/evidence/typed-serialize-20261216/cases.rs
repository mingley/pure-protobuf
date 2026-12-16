// Construct or serialize generated messages using the same public APIs
// as tonic-bench. Keep setup and checking outside every measured window.
#[derive(Default)]
struct Sample {
    cpu: u128,
    wall: u128,
    #[cfg(feature = "allocations")]
    calls: u64,
    #[cfg(feature = "allocations")]
    bytes: u64,
}

impl Sample {
    fn record(&mut self, n: u64, mut op: impl FnMut(u64)) {
        let start = cpu_ns();
        let wall = std::time::Instant::now();
        #[cfg(feature = "allocations")]
        count::start();
        output_window(n, &mut op);
        #[cfg(feature = "allocations")]
        {
            let (calls, size) = count::stop();
            self.calls += calls;
            self.bytes += size;
        }
        self.wall += wall.elapsed().as_nanos();
        self.cpu += cpu_ns() - start;
    }
}

fn exercise<T>(
    op: &str,
    n: u64,
    rounds: usize,
    build: impl Fn() -> T,
    parse: impl Fn() -> T,
    emit: impl Fn(&T) -> Vec<u8>,
    expected: &[u8],
) {
    assert_eq!(emit(&build()), expected);
    let specimen = parse();
    assert_eq!(emit(&specimen), expected);
    assert_eq!(emit(&specimen), expected);
    let mut sample = Sample::default();
    match op {
        "first" => {
            // A separate parsed value for each first encode. No value is
            // serialized before its own window. Drop outputs inside it.
            for _ in 0..n / 10 {
                black_box(emit(&parse()));
            }
            for _ in 0..rounds {
                let messages: Vec<_> = (0..n).map(|_| parse()).collect();
                sample.record(n, |_| {
                    for m in &messages {
                        black_box(emit(m));
                    }
                });
            }
        }
        "cached" => {
            let message = build();
            let mut repeat = |n| {
                for _ in 0..n {
                    black_box(emit(black_box(&message)));
                }
            };
            repeat(n / 10);
            sample.record(n * rounds as u64, &mut repeat);
        }
        "build" => {
            let mut repeat = |n| {
                for _ in 0..n {
                    black_box(build());
                }
            };
            repeat(n / 10);
            sample.record(n * rounds as u64, &mut repeat);
        }
        _ => panic!("unknown operation"),
    }
    #[cfg(feature = "allocations")]
    println!("{},{}", sample.calls, sample.bytes);
    #[cfg(not(feature = "allocations"))]
    println!("{},{}", sample.cpu, sample.wall);
}

fn main() {
    let a = std::env::args().collect::<Vec<_>>();
    assert_eq!(a.len(), 6, "peer op shape iterations rounds");
    let (peer, op, shape) = (a[1].as_str(), a[2].as_str(), a[3].as_str());
    let n: u64 = a[4].parse().unwrap();
    let rounds: usize = a[5].parse().unwrap();
    assert!((1..=10_000).contains(&n) && rounds > 0);
    let unknown = [8, 0, 18, 0];
    assert_eq!(p::Empty::parse(&unknown).unwrap().serialize().unwrap(), unknown);
    macro_rules! bench {
        ($ty:ident, $native:expr, $prost:expr) => {{
            let expected = ($prost)().encode_to_vec();
            // Explicit proto3 default values parse to omitted fields, so
            // exercise a dirty zero-size cache independently of Empty.
            let wire: &[u8] = match shape {
                "id0" => &[8, 0],
                "name0" => &[10, 0],
                _ => &expected,
            };
            match peer {
                "pbrs" => exercise(
                    op, n, rounds, $native,
                    || p::$ty::parse(black_box(wire)).unwrap(),
                    |value| value.serialize().unwrap(), &expected,
                ),
                "prost" => exercise(
                    op, n, rounds, $prost,
                    || r::$ty::decode(black_box(wire)).unwrap(),
                    |value| value.encode_to_vec(), &expected,
                ),
                _ => panic!("unknown peer"),
            }
        }};
    }
    match shape {
        "empty" => bench!(Empty, p::Empty::new, || r::Empty {}),
        "id0" | "id7" | "idwide" => {
            let id = match shape {
                "id0" => 0,
                "id7" => 7,
                _ => i64::MIN,
            };
            bench!(Id, || {
                let mut m = p::Id::new();
                m.set_id(id);
                m
            }, || r::Id { id });
        }
        "name0" | "ada" | "name80" => {
            let name = match shape {
                "name0" => "",
                "ada" => "ada",
                _ => "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            };
            bench!(Name, || {
                let mut m = p::Name::new();
                m.set_name(name);
                m
            }, || r::Name { name: name.into() });
        }
        _ => panic!("unknown shape"),
    }
}
