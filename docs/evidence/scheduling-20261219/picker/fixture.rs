// Only slots.len() is read. Arc and both relaxed atomics come from the actual pool.
use std::hint::black_box;
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
use std::time::Instant;
#[derive(Debug, Eq, PartialEq)]
struct Status(&'static str);
impl Status { fn unavailable(reason: &'static str) -> Self { Self(reason) } }
// LOAD
struct ChannelInner {
    slots: Vec<u8>,
    loads: Vec<Arc<SlotLoad>>,
    next: AtomicUsize,
}
impl ChannelInner {
    fn pool(width: usize, length: usize) -> Self {
        Self {
            slots: vec![0; width],
            loads: (0..length).map(|_| Arc::new(SlotLoad::new())).collect(),
            next: AtomicUsize::new(0),
        }
    }
    // PICK
}
type Pick = fn(&ChannelInner) -> Result<usize, Status>;
const PICKS: &[(&str, Pick)] = &[
    // CASES
];
fn set(load: &SlotLoad, count: usize, limit: usize) {
    load.in_flight.store(count, Ordering::Relaxed);
    load.max_streams.store(limit, Ordering::Relaxed);
}
fn random(seed: &mut u64) -> usize {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (*seed >> 16) as usize
}
const WIDTHS: &[usize] = &[0,1,2,3,4,7,8,15,16,63,64,255,256];
fn verify(pool: &ChannelInner, seed: usize) {
    pool.next.store(seed, Ordering::Relaxed);
    let expect = (PICKS[0].1)(pool);
    let next = seed.wrapping_add(usize::from(pool.slots.len() > 1));
    assert_eq!(pool.next.load(Ordering::Relaxed), next);
    for &(name, pick) in &PICKS[1..] {
        pool.next.store(seed, Ordering::Relaxed);
        let actual = pick(pool);
        assert_eq!(actual, expect, "{name}, width {}, seed {seed}, loads {:?}",
                   pool.slots.len(), pool.loads.iter().map(|l| l.snapshot()).collect::<Vec<_>>());
        assert_eq!(pool.next.load(Ordering::Relaxed), next, "{name}");
    }
}
fn differential() {
    let mut checks: usize = 0;
    let values = [0,1,2,usize::MAX];
    for n in 0usize..=5 {
        for len in 0..=(n+1).min(5) {
            let pool = ChannelInner::pool(n, len);
            for mut digits in 0..16usize.pow(len as u32) {
                for load in &pool.loads {
                    set(load, values[digits & 3], values[(digits >> 2) & 3]);
                    digits >>= 4;
                }
                for seed in (0..n.max(1)).chain([usize::MAX - 1, usize::MAX]) {
                    verify(&pool, seed);
                    checks += 1;
                }
            }
        }
    }
    println!("exhaustive cases {checks}, variants {}", PICKS.len());
    let mut seed = 0x7d65afde;
    let mut wide = 0;
    for &n in WIDTHS {
        for len in [0,n/2,n.saturating_sub(1),n,n+1] {
            let pool = ChannelInner::pool(n, len);
            for _ in 0..48 {
                for load in &pool.loads {
                    let a = random(&mut seed);
                    let b = random(&mut seed);
                    set(load, if a%19 == 0 {usize::MAX} else {a%20},
                              if b%11 == 0 {usize::MAX} else {b%16});
                }
                for start in (0..n.max(1)).chain([random(&mut seed),usize::MAX]) {
                    verify(&pool,start);
                    wide += 1;
                }
            }
        }
    }
    println!("wider and irregular cases {wide}");
}
#[inline(never)]
fn sample(pool: &ChannelInner, pick: Pick, reps: usize, seed: usize) -> (u128, usize) {
    pool.next.store(seed, Ordering::Relaxed);
    let mut sum = 0usize;
    let start = Instant::now();
    for _ in 0..reps {
        let chosen = pick(black_box(pool)).unwrap_or(usize::MAX);
        sum = sum.wrapping_add(black_box(chosen));
    }
    (start.elapsed().as_nanos(), sum)
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args[1] == "verify" {return differential();}
    let blocks: usize = args[1].parse().unwrap();
    let work: usize = args[2].parse().unwrap();
    let mut random_seed = 0x7d65afde;
    let mut rows = Vec::new();
    for &n in WIDTHS {
        for shape in ["no_slots","idle","partial","one_idle","busy","busy_varied","mixed","saturated"] {
            if (n == 0) != (shape == "no_slots") {continue}
            let pool = ChannelInner::pool(n, n);
            for (i, load) in pool.loads.iter().enumerate() {
                let (count, limit) = match shape {
                    "idle" => (0, 16),
                    "partial" => (if i%4 == 0 {0} else {2}, 16),
                    "one_idle" => (usize::from(i+1<n), 16),
                    "busy" => (2,16),
                    "busy_varied" => (1 + random(&mut random_seed)%7, 16),
                    "mixed" => (1 + random(&mut random_seed)%7, 4),
                    "saturated" => (3 + random(&mut random_seed)%6, 3),
                    _ => unreachable!(),
                };
                set(load, count, limit);
            }
            rows.push((n,shape,pool));
        }
    }
    println!("width,shape,block,order,role,reps,elapsed_ns,checksum");
    for block in 0..blocks {
        for idx in (1..rows.len()).rev() {
            let j = random(&mut random_seed)%(idx+1);
            rows.swap(idx,j);
        }
        for (n,shape,pool) in &rows {
            let reps = work / if *n <= 1 {3} else {12+2*n};
            let seed = random(&mut random_seed)%4096;
            let mut sum = None;
            for order in 0..PICKS.len() {
                let idx = (order + block) % PICKS.len();
                let (name,pick) = PICKS[idx];
                black_box(sample(pool, pick, 128, seed));
                let (time, value) = sample(pool, pick, reps, seed);
                if let Some(expected) = sum {assert_eq!(expected, value, "{name}");}
                sum = Some(value);
                println!("{n},{shape},{block},{order},{name},{reps},{time},{value}");
            }
        }
    }
}
