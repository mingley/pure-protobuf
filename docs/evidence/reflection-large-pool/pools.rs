// build.sh supplies the same batch, measure, allocator, and process clock as
// the mixed-type consumer. Each invocation owns exactly one pool.
use pbrs::{Cardinality, FieldDescriptor, FieldType, MessageDescriptor, Presence};

static WIRE: &[u8] = &[10, 1, 1];

fn register(n: usize) -> DescriptorPool {
    let mut pool = DescriptorPool::new();
    for i in 0..n {
        let field = FieldDescriptor::new(
            "ids",
            1,
            FieldType::Int32,
            Cardinality::Repeated,
            Presence::Explicit,
        );
        pool.register_message(
            MessageDescriptor::builder(format!("study.T{i}"))
                .field(field)
                .build(),
        );
    }
    pool
}

fn setup<T>(create: impl FnOnce() -> T) -> T {
    #[cfg(feature = "measure-alloc")]
    {
        let mut value = None;
        let (calls, bytes, freed) = meter::batch(|| value = Some(create()));
        println!("setup {calls} {bytes} {freed}");
        value.unwrap()
    }
    #[cfg(not(feature = "measure-alloc"))]
    {
        let start = clock();
        let value = create();
        println!("setup {}", clock() - start);
        value
    }
}

#[cfg(not(feature = "measure-alloc"))]
fn first(label: &str, indices: &[usize], readers: usize, read: &(impl Fn(usize) + Sync)) {
    use std::{sync::Barrier, thread, time::Instant};
    // No worker sees a type before its first measured read. Each type belongs
    // to one worker, including when the cohort is smaller than the thread count.
    let ready = Barrier::new(readers);
    let worker = |id: usize| {
        let mut samples = Vec::with_capacity(indices.len().div_ceil(readers));
        ready.wait();
        let start = clock();
        for &i in indices.iter().skip(id).step_by(readers) {
            let begin = Instant::now();
            read(i);
            samples.push(begin.elapsed().as_nanos());
        }
        (start, clock(), samples)
    };
    let runs = thread::scope(|scope| {
        let threads: Vec<_> = (0..readers)
            .map(|id| scope.spawn(move || worker(id)))
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    let cpu = runs.iter().map(|r| r.1).max().unwrap() - runs.iter().map(|r| r.0).min().unwrap();
    let mut samples: Vec<_> = runs.into_iter().flat_map(|r| r.2).collect();
    assert_eq!(samples.len(), indices.len());
    samples.sort_unstable();
    let p = |q: usize| samples[(q * samples.len()).div_ceil(100) - 1];
    println!("{label} {} {cpu} {} {}", samples.len(), p(50), p(99));
}

fn exercise(
    mode: &str,
    readers: usize,
    n: usize,
    read: impl Fn(usize) + Sync,
    check: impl Fn(usize),
) {
    let reversed = |i: usize| i.reverse_bits() >> (usize::BITS - n.trailing_zeros());
    let mut start = 0;
    for active in [2, 8, 64, n] {
        if active > n || active <= start {
            continue;
        }
        // Successive prefixes of the bit reversal warm evenly spaced subsets.
        let cold: Vec<_> = (start..active).map(reversed).collect();
        let label = format!("{active}.first");
        #[cfg(feature = "measure-alloc")]
        {
            let (calls, bytes, freed) = meter::batch(|| {
                for &i in &cold {
                    read(i);
                }
            });
            println!("{label} {calls} {bytes} {freed}");
        }
        #[cfg(not(feature = "measure-alloc"))]
        if mode == "cost" {
            batch(cold.len(), &|i| read(cold[i]));
            println!("{label}");
        } else {
            first(&label, &cold, readers, &read);
        }
        for &i in &cold {
            check(i);
        }
        start = active;
        let mut order: Vec<_> = (0..active).map(reversed).collect();
        for kind in ["reverse", "ordered", "random"] {
            if kind == "ordered" {
                order.sort_unstable();
            }
            if kind == "random" {
                let mut seed = 0xa19c_37e5_u32;
                for i in (1..active).rev() {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    order.swap(i, seed as usize % (i + 1));
                }
            }
            let label = format!("{active}.{kind}");
            measure(&label, mode, readers, |id, i| {
                let offset = id * (active / readers).max(1);
                read(order[(i + offset) & (active - 1)]);
            });
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[1].as_str();
    let source = args[2].as_str();
    let readers = args[3].parse().unwrap();
    let n: usize = args[4].parse().unwrap();
    assert!(n.is_power_of_two() && (2..=4096).contains(&n));
    let bytes = fs::read(format!("pool{n}.fds")).unwrap();
    if source == "peer" {
        let pool = setup(|| OtherPool::decode(bytes.as_slice()).unwrap());
        let types: Vec<_> = (0..n)
            .map(|i| pool.get_message_by_name(&format!("study.T{i}")).unwrap())
            .collect();
        let parse = |i: usize| Other::decode(types[i].clone(), black_box(WIRE)).unwrap();
        exercise(
            mode,
            readers,
            n,
            |i| drop(black_box(parse(i))),
            |i| assert_eq!(parse(i).encode_to_vec(), WIRE),
        );
    } else {
        let pool = setup(|| {
            Arc::new(match source {
                "register" => register(n),
                "file" => DescriptorPool::from_file_descriptor_set(&bytes).unwrap(),
                _ => panic!("unknown source"),
            })
        });
        let types: Vec<_> = (0..n)
            .map(|i| pool.get_message(&format!("study.T{i}")).unwrap())
            .collect();
        let parse = |i: usize| {
            DynamicMessage::parse_with_pool(types[i].clone(), Some(pool.clone()), black_box(WIRE))
                .unwrap()
        };
        exercise(
            mode,
            readers,
            n,
            |i| drop(black_box(parse(i))),
            |i| assert_eq!(parse(i).serialize().unwrap(), WIRE),
        );
    }
}
