//! Measure publication of a decoded packed field on one thread.
#![forbid(unsafe_code)]

use pbrs::rt::{PackedCodec, VarintI32, VarintU32, Wire};
use rustix::time::{ClockId, clock_gettime};
use std::cell::OnceCell;
use std::hint::black_box;
use std::mem::{align_of, size_of};
use std::sync::OnceLock;
use std::time::Instant;

trait Cache<T>: Default {
    fn read(&self, init: impl FnOnce() -> Vec<T>) -> &Vec<T>;
}

impl<T> Cache<T> for OnceLock<Vec<T>> {
    fn read(&self, init: impl FnOnce() -> Vec<T>) -> &Vec<T> {
        self.get_or_init(init)
    }
}

// Size-match the std cache on Linux x86-64. This arm cannot be shared.
#[derive(Default)]
#[repr(C)]
struct Local<T>(OnceCell<Vec<T>>, u64);

impl<T: Default> Cache<T> for Local<T> {
    fn read(&self, init: impl FnOnce() -> Vec<T>) -> &Vec<T> {
        self.0.get_or_init(init)
    }
}

#[repr(C)]
struct Field<K> {
    wire: Option<Wire>,
    decoded: K,
    encoded: OnceLock<Vec<u8>>,
}

impl<K: Default> Field<K> {
    fn new(input: &[u8]) -> Box<Self> {
        Box::new(Self {
            wire: Some(Wire::child_window(&mut None, input, 2, input.len())),
            decoded: K::default(),
            encoded: OnceLock::new(),
        })
    }
}

// One shared function per codec. All these payloads have eight terminators,
// so the production decoded_capacity() reservation is exactly eight slots.
#[inline(never)]
fn materialize<C: PackedCodec>(wire: &Option<Wire>) -> Vec<C::Elem> {
    let mut values = Vec::with_capacity(8);
    C::decode(wire.as_ref().unwrap().as_slice(), &mut values).unwrap();
    values
}

fn sum<T: Copy + Into<i64>>(values: &[T]) -> u64 {
    values.iter().map(|&v| -> i64 { v.into() }).sum::<i64>() as u64
}

fn cpu_ns() -> u64 {
    let t = clock_gettime(ClockId::ProcessCPUTime);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

fn measure<C, K, const N: usize>(original: [C::Elem; 8], reads: u64, iterations: u64)
where
    C: PackedCodec,
    C::Elem: Into<i64> + std::fmt::Debug,
    K: Cache<C::Elem>,
{
    assert_eq!((size_of::<K>(), align_of::<K>()), (32, 8));
    assert_eq!(size_of::<Field<K>>(), 104);

    // Reproduce tests/proof/codec_benchmark/src/main.rs, including the
    // field header in the fingerprint. Validate every input before timing.
    let mut seed = 0x6a09_e667_f3bc_c909_u64;
    let mut hash = 0xcbf29ce484222325_u64;
    let inputs: [Vec<u8>; N] = std::array::from_fn(|_| {
        let mut values = original;
        if N > 1 {
            for i in (1..values.len()).rev() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                values.swap(i, (seed % (i as u64 + 1)) as usize);
            }
        }
        let mut wire = vec![10, 0];
        C::encode(&values, &mut wire);
        wire[1] = (wire.len() - 2) as u8;
        C::validate(&wire[2..]).unwrap();
        let field = Field::<K>::new(&wire);
        let decoded = field.decoded.read(|| materialize::<C>(&field.wire));
        assert_eq!(decoded.as_slice(), values);
        assert_eq!(decoded.capacity(), 8);
        assert_eq!(
            decoded.as_ptr(),
            field.decoded.read(|| unreachable!()).as_ptr()
        );
        for &byte in &wire {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        wire
    });

    let execute = |count| {
        let mut total = 0_u64;
        for i in 0..count {
            let field = Field::<K>::new(black_box(&inputs[i as usize % N]));
            for _ in 0..reads {
                let f = black_box(field.as_ref());
                let values = f.decoded.read(|| materialize::<C>(&f.wire));
                total += black_box(sum(values));
            }
            drop(black_box(field));
        }
        total
    };
    let checksum = sum(&original);
    let warm = iterations / 10;
    assert_eq!(execute(warm), checksum * reads * warm);
    let start = cpu_ns();
    let wall = Instant::now();
    let total = execute(iterations);
    let wall_ns = wall.elapsed().as_nanos();
    let elapsed = cpu_ns() - start;
    assert_eq!(total, checksum * reads * iterations);
    println!(
        "{elapsed},{wall_ns},{checksum},{hash:016x},{},{}",
        inputs[0].len(),
        N
    );
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let reads = args[3].parse().unwrap();
    let iterations = args[4].parse().unwrap();
    macro_rules! run {
        ($codec:ty, $n:literal, $values:expr) => {
            match args[2].as_str() {
                "lock" => measure::<$codec, OnceLock<Vec<_>>, $n>($values, reads, iterations),
                "cell" => measure::<$codec, Local<_>, $n>($values, reads, iterations),
                _ => unreachable!(),
            }
        };
    }
    let signed = [7, 128, 16_384, -1, 0, 1 << 21, 1 << 28, 42];
    let unsigned = [7, 128, 16_384, u32::MAX, 0, 1 << 21, 1 << 28, 42];
    match args[1].as_str() {
        "packed_int32_8" => run!(VarintI32, 1, signed),
        "packed_uint32_8" => run!(VarintU32, 1, unsigned),
        "shuffled_int32_8" => run!(VarintI32, 128, signed),
        "shuffled_uint32_8" => run!(VarintU32, 128, unsigned),
        _ => unreachable!(),
    }
}
