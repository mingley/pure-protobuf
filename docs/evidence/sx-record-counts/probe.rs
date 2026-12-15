// build.sh supplies the generated SX modules, preflight and proof counters.
fn read_pbrs(m: &native::Large) -> u64 {
    sum(m
        .records()
        .iter()
        .map(|r| sum(r.counts().iter().map(u64::from))))
}

fn read_prost(m: &peer::Large) -> u64 {
    sum(m
        .records
        .iter()
        .map(|r| sum(r.counts.iter().copied().map(u64::from))))
}

fn edit_pbrs(m: &mut native::Large) {
    let mut records = m.records_mut().iter_mut();
    while let Some(mut record) = records.next() {
        record.counts_mut().push(99);
    }
}

fn edit_prost(m: &mut peer::Large) {
    for record in &mut m.records {
        record.counts.push(99);
    }
}

fn write_pbrs(m: &native::Large) -> Vec<u8> {
    let mut bytes = Vec::new();
    m.encode(&mut bytes).unwrap();
    bytes
}

fn write_prost(m: &peer::Large) -> Vec<u8> {
    let mut bytes = Vec::new();
    m.encode(&mut bytes).unwrap();
    bytes
}

#[inline(never)]
fn record_window(f: &mut dyn FnMut(), batch: usize) {
    for _ in 0..batch {
        f();
    }
}

fn sample<T>(n: usize, batch: usize, mut setup: impl FnMut() -> T, mut run: impl FnMut(&T)) {
    #[cfg(not(feature = "allocations"))]
    let mut times = Vec::<u128>::with_capacity(n);
    #[cfg(not(feature = "allocations"))]
    let mut cpu = 0u128;
    #[cfg(feature = "allocations")]
    let mut requests = 0u64;
    #[cfg(feature = "allocations")]
    let mut bytes = 0u64;
    for _ in 0..n {
        let prepared = setup();
        let mut op = || run(black_box(&prepared));
        #[cfg(feature = "allocations")]
        count::start();
        #[cfg(not(feature = "allocations"))]
        let t0 = (cpu_ns(), std::time::Instant::now());
        record_window(&mut op, batch);
        #[cfg(not(feature = "allocations"))]
        {
            let elapsed = t0.1.elapsed().as_nanos();
            cpu += cpu_ns() - t0.0;
            times.push(elapsed);
        }
        #[cfg(feature = "allocations")]
        {
            let (calls, size) = count::stop();
            requests += calls;
            bytes += size;
        }
    }
    #[cfg(feature = "allocations")]
    println!("{requests} {bytes} {}", n * batch);
    #[cfg(not(feature = "allocations"))]
    {
        times.sort_unstable();
        println!(
            "{cpu} {} {} {batch} {n}",
            times[(n - 1) / 2],
            times[(99 * n).div_ceil(100) - 1]
        );
    }
}

fn main() {
    let args: Vec<_> = env::args().collect();
    let data = PathBuf::from(&args[1]);
    let load = |s: &str| fs::read(data.join(format!("{s}.pb"))).unwrap();
    let large = load("large");
    let numbers = load("numbers");
    let small = load("small");
    if args[2] == "check" {
        check::<native::Small, peer::Small>(&small);
        check_packed(&numbers, &large);
        let mut a = native::Large::parse(&large).unwrap();
        let mut b = peer::Large::decode(large.as_slice()).unwrap();
        assert_eq!(b.records.len(), 1000);
        assert_eq!(read_pbrs(&a), read_prost(&b));
        edit_pbrs(&mut a);
        edit_prost(&mut b);
        assert_eq!(write_pbrs(&a), write_prost(&b));
        return;
    }
    let mode = &*args[3];
    let n = args[4].parse().unwrap();
    macro_rules! run {
        ($parse:expr, $read:ident, $write:ident, $edit:ident, $small:expr, $numbers:expr) => {{
            let parse = || $parse(black_box(large.as_slice()));
            match mode {
                "parse" => sample(
                    n,
                    1,
                    || (),
                    |_| {
                        black_box(parse());
                    },
                ),
                "read" => sample(
                    n,
                    1,
                    || (),
                    |_| {
                        black_box($read(&parse()));
                    },
                ),
                "first" => sample(n, 1, parse, |m| {
                    black_box($read(m));
                }),
                "second" => sample(
                    n,
                    1,
                    || {
                        let m = parse();
                        black_box($read(&m));
                        m
                    },
                    |m| {
                        black_box($read(m));
                    },
                ),
                "forward" => sample(
                    n,
                    1,
                    || (),
                    |_| {
                        black_box($write(&parse()));
                    },
                ),
                "edit" => sample(
                    n,
                    1,
                    || (),
                    |_| {
                        let mut m = parse();
                        black_box($read(&m));
                        $edit(&mut m);
                        black_box($write(&m));
                    },
                ),
                "small" => sample(
                    n,
                    256,
                    || (),
                    |_| {
                        black_box($small(black_box(small.as_slice())));
                    },
                ),
                "numbers" => sample(
                    n,
                    16,
                    || (),
                    |_| {
                        black_box($numbers(black_box(numbers.as_slice())));
                    },
                ),
                _ => panic!("unknown operation"),
            }
        }};
    }
    match args[2].as_str() {
        "pbrs" => run!(
            |b| native::Large::parse(b).unwrap(),
            read_pbrs,
            write_pbrs,
            edit_pbrs,
            |b| native::Small::parse(b).unwrap(),
            |b| native::Numbers::parse(b).unwrap()
        ),
        "prost" => run!(
            |b| peer::Large::decode(b).unwrap(),
            read_prost,
            write_prost,
            edit_prost,
            |b| peer::Small::decode(b).unwrap(),
            |b| peer::Numbers::decode(b).unwrap()
        ),
        _ => panic!("unknown library"),
    }
}
