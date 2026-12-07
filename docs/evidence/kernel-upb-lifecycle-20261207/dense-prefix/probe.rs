use protobuf::{ClearAndParse, Parse, Serialize};
use std::hint::black_box;

#[allow(nonstandard_style, unused)]
mod cases {
    mod generated {
        include!("cases.rs");
    }
    pub use generated::*;
}
#[allow(nonstandard_style, unused)]
mod wide {
    mod generated {
        include!("wide.u.pb.rs");
    }
    pub use generated::*;
}
#[allow(nonstandard_style, unused)]
mod controls {
    mod generated {
        include!("controls.u.pb.rs");
    }
    pub use generated::*;
}

#[cfg(not(feature = "meter"))]
#[derive(Clone, Copy, Default)]
struct State;

#[cfg(feature = "meter")]
#[derive(Clone, Copy, Default)]
struct State {
    requests: u64,
    requested_bytes: u64,
    frees: u64,
    live_bytes: i64,
}

#[cfg(feature = "meter")]
mod counting {
    use super::State;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed};
    struct Counting;
    static REQUESTS: AtomicU64 = AtomicU64::new(0);
    static BYTES: AtomicU64 = AtomicU64::new(0);
    static FREES: AtomicU64 = AtomicU64::new(0);
    static LIVE: AtomicI64 = AtomicI64::new(0);
    fn request(new: usize, old: usize) {
        REQUESTS.fetch_add(1, Relaxed);
        BYTES.fetch_add(new as u64, Relaxed);
        LIVE.fetch_add(new as i64 - old as i64, Relaxed);
    }
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let p = System.alloc(l);
            if !p.is_null() {
                request(l.size(), 0);
            }
            p
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            let p = System.alloc_zeroed(l);
            if !p.is_null() {
                request(l.size(), 0);
            }
            p
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            let new = System.realloc(p, l, n);
            if !new.is_null() {
                request(n, l.size());
            }
            new
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            FREES.fetch_add(1, Relaxed);
            LIVE.fetch_sub(l.size() as i64, Relaxed);
            System.dealloc(p, l);
        }
    }
    #[global_allocator]
    static ALLOC: Counting = Counting;
    pub fn snapshot() -> State {
        State {
            requests: REQUESTS.load(Relaxed),
            requested_bytes: BYTES.load(Relaxed),
            frees: FREES.load(Relaxed),
            live_bytes: LIVE.load(Relaxed),
        }
    }
}

#[cfg(not(feature = "meter"))]
fn cpu_ns() -> u64 {
    #[repr(C)]
    struct Timespec {
        sec: std::os::raw::c_long,
        nsec: std::os::raw::c_long,
    }
    extern "C" {
        fn clock_gettime(clock: i32, out: *mut Timespec) -> i32;
    }
    let mut t = Timespec { sec: 0, nsec: 0 };
    assert_eq!(unsafe { clock_gettime(2, &mut t) }, 0);
    t.sec as u64 * 1_000_000_000 + t.nsec as u64
}
const FULL: &[u8] = include_bytes!("../wire.bin");
fn add_varint(data: &mut Vec<u8>, mut n: u64) {
    loop {
        if n < 128 {
            data.push(n as u8);
            return;
        }
        data.push(n as u8 | 128);
        n >>= 7;
    }
}
fn fixture(name: &str) -> Vec<u8> {
    if name == "empty" {
        return Vec::new();
    }
    if name == "required" {
        return vec![8, 7, 16, 3];
    }
    if name == "oneof" {
        return vec![8, 1, 0x88, 4, 2, 0x90, 4, 7, 0xa0, 4, 3];
    }
    if name == "shuffled" {
        let chunks = [&FULL[0..2], &FULL[2..4], &FULL[4..6], &FULL[6..8], &FULL[8..14], &FULL[14..23]];
        let mut w=Vec::new();
        for i in [5,2,4,1,0,3] { w.extend_from_slice(chunks[i]); }
        return w;
    }
    if name == "repeated" {
        let mut w=FULL.to_vec();
        for _ in 0..8 { w.extend_from_slice(&FULL[8..14]); }
        return w;
    }
    if name=="unknown_first" {
        let mut w=vec![0xa8,8,9];w.extend_from_slice(FULL);return w;
    }
    if name == "wide_id" { return vec![8,1]; }
    if name == "wide_late" { return vec![8,1,0x80,4,7]; }
    if name == "wide_reverse" { return vec![0x80,4,7,8,1]; }
    if name == "wide_repeat" {
        let mut w=vec![8,1];
        for _ in 0..8 { w.extend_from_slice(&[0x80,4,7]); }
        return w;
    }
    if name == "wide_unknown" { return vec![8,1,0xa8,8,7]; }
    if name == "sparse" {
        return vec![8, 1, 0xf8, 0xff, 1, 7];
    }
    if name == "mixed" || name == "live4" {
        return FULL.to_vec();
    }
    if name == "map" {
        return b"\x0a\x0c\x0a\x01k\x12\x07abcdefg".to_vec();
    }
    let mut out = FULL.to_vec();
    let n = match name {
        "known" => 0,
        "varint" | "bytes" | "group" | "fixed" | "forward" => 1,
        "two" => 2,
        "eight" => 8,
        "many" => 32,
        _ => panic!("unknown fixture"),
    };
    for i in 0..n {
        let field = 133 + i as u64;
        let kind = match name {
            "bytes" => 2,
            "group" => 3,
            "fixed" => 5,
            _ => 0,
        };
        add_varint(&mut out, field * 8 + kind);
        match kind {
            0 => add_varint(&mut out, 300 + i),
            2 => out.extend_from_slice(b"\x05hello"),
            3 => {
                out.extend_from_slice(&[8, 7]);
                add_varint(&mut out, field * 8 + 4);
            }
            5 => out.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]),
            _ => unreachable!(),
        }
    }
    out
}
fn scalar(m: &cases::Scalars) -> u64 {
    m.id() as u64
        ^ ((m.seq() as u64) << 8)
        ^ ((m.ok() as u64) << 16)
        ^ ((i32::from(m.status()) as u64) << 24)
        ^ (m.ts() as u64)
        ^ m.lat().to_bits()
}
const D: u64 = 7 ^ (3 << 8) ^ (1 << 16) ^ (1 << 24) ^ 1_700_000_000 ^ 1.5_f64.to_bits();
fn scalar_read(w: &[u8]) -> u64 {
    scalar(&cases::Scalars::parse(w).unwrap())
}
fn scalar_forward(w: &[u8]) -> u64 {
    let m = cases::Scalars::parse(w).unwrap();
    let b = black_box(m.serialize().unwrap());
    scalar(&m) ^ b.len() as u64 ^ u64::from(*b.last().unwrap())
}
type Operation = fn(&[u8]) -> u64;
fn operation(name: &str, data: &[u8]) -> (Operation, u64) {
    match name {
        "empty" => (
            |w| {
                let m = cases::Empty::parse(w).unwrap();
                black_box(&m);
                0
            },
            0,
        ),
        "wide_id" | "wide_unknown" => (|w| {
            wide::Wide::parse(w).unwrap().id() as u64
        },1),
        "wide_late" | "wide_reverse" | "wide_repeat" => (|w| {
            let m=wide::Wide::parse(w).unwrap(); (m.id()+m.n64()) as u64
        },8),
        "sparse" => (|w| {
            let m = wide::Sparse::parse(w).unwrap();
            (m.id() + m.far()) as u64
        }, 8),
        "mixed" => (|w| {
            let s = scalar_read(w);
            let r = controls::Required::parse(black_box(&[8, 7, 16, 3])).unwrap();
            s ^ (r.number() + r.marker()) as u64
        }, D ^ 10),
        "live4" => (|w| {
            let ms = [cases::Scalars::parse(w).unwrap(), cases::Scalars::parse(w).unwrap(),
                      cases::Scalars::parse(w).unwrap(), cases::Scalars::parse(w).unwrap()];
            ms.iter().fold(0u64, |sum, m| sum.wrapping_add(scalar(m)))
        }, D.wrapping_mul(4)),
        "required" => (
            |w| {
                let m = controls::Required::parse(w).unwrap();
                (m.number() + m.marker()) as u64
            },
            10,
        ),
        "oneof" => (
            |w| {
                let m = wide::Wide::parse(w).unwrap();
                (m.id() + m.b() + m.many().get(0).unwrap()) as u64
            },
            11,
        ),
        "map" => (
            |w| {
                let m = cases::Headers::parse(w).unwrap();
                let (k, v) = m.h().iter().next().unwrap();
                u64::from(k.as_bytes() == b"k") + 7 * u64::from(v.as_bytes() == b"abcdefg")
            },
            8,
        ),
        "forward" => (
            scalar_forward,
            D ^ data.len() as u64 ^ u64::from(*data.last().unwrap()),
        ),
        _ => (scalar_read, D),
    }
}
#[inline(never)]
fn run(op: Operation, w: &[u8], n: u64, want: u64) -> u64 {
    let op = black_box(op);
    let mut sum = 0u64;
    for _ in 0..n {
        sum = sum.wrapping_add(black_box(op(black_box(w))));
    }
    assert_eq!(sum, want.wrapping_mul(n));
    sum
}
fn verify() {
    use protobuf::{Clear, MergeFrom};
    for name in [
        "known", "varint", "two", "eight", "many", "bytes", "fixed", "group", "forward",
    ] {
        let wire = fixture(name);
        let m = cases::Scalars::parse(&wire).unwrap();
        assert_eq!(m.serialize().unwrap(), wire);
        assert_eq!(m.clone().serialize().unwrap(), wire);
        let mut dst = cases::Scalars::new();
        dst.merge_from(m.as_view());
        assert_eq!(dst.serialize().unwrap(), wire);
        dst.clear();
        assert!(dst.serialize().unwrap().is_empty());
    }
    let known = fixture("known");
    let one = fixture("varint");
    let bytes = fixture("bytes");
    let mut m = cases::Scalars::parse(&one).unwrap();
    m.merge_from_bytes(&bytes[known.len()..]).unwrap();
    assert_eq!(
        m.serialize().unwrap(),
        [one.as_slice(), &bytes[known.len()..]].concat()
    );
    m.clear_and_parse(&known).unwrap();
    assert_eq!(m.serialize().unwrap(), known);
    for bad in [
        &[0xaa, 8, 2, 0xff][..],
        &[0xab, 8, 0xb4, 8][..],
        &[0xa8, 8, 0x80][..],
    ] {
        assert!(cases::Scalars::parse(bad).is_err());
    }
    assert!(controls::Required::parse(&[0xa8, 8, 1]).is_err());
    for c in ["empty", "required", "oneof", "map"] {
        let wire = fixture(c);
        let (op, want) = operation(c, &wire);
        run(op, &wire, 1, want);
    }
}
fn check_unordered_descriptors() {
    use protobuf::__internal::{Private,runtime::{FieldKind,FieldType,MiniTable,MiniTablePtr,UpbGetMessagePtrMut}};
    // These manually assembled raw tables deliberately contain aliases.
    for (nums, wire, expected) in [
        ([2,2,1,4,5,6], &[8,7,16,5][..], [Some(5),None,Some(7),None,None,None]),
        ([1,3,3,4,5,6], &[8,7,16,6,24,5,24,9][..], [Some(7),Some(9),None,None,None,None]),
        ([1,2,3,2,5,6], &[8,1,16,2,24,3,16,7][..], [Some(1),Some(7),Some(3),None,None,None]),
        ([1,20,3,4,5,6], &[24,5,8,2,24,9][..], [Some(2),None,Some(9),None,None,None]),
    ] {
        let mut message=cases::Scalars::new();
        let handle=message.get_ptr_mut(Private).raw();
        let original=unsafe{handle.as_ref().mt};
        let mut fields=unsafe{(*original.0).fields.clone()};
        for (field,num) in fields.iter_mut().zip(nums) {field.number=num;field.ty=FieldType::Int64;}
        let local=MiniTable{fields,is_map:false,enforce_utf8:false};
        unsafe{(*handle.as_ptr()).mt=MiniTablePtr(&local)};
        message.merge_from_bytes(wire).unwrap();
        let raw=unsafe{handle.as_ref()};
        for (slot,expected) in raw.slots.iter().zip(expected) {
            match (slot,expected) {
                (FieldKind::Empty,None)=>(),
                (FieldKind::I64(n),Some(v))=>assert_eq!(*n,v),
                _=>panic!("wrong first matching field"),
            }
        }
        assert!(message.merge_from_bytes(&[0]).is_err());
        unsafe{(*handle.as_ptr()).mt=original};
    }
}
fn verify_raw() {
    use protobuf::__internal::{Private, runtime::UpbGetMessagePtr};
    use protobuf::Clear;
    let mut message = cases::Scalars::parse(FULL).unwrap();
    {
        let ptr = message.get_ptr(Private).raw();
        let raw = unsafe { ptr.as_ref() };
        let flags: &Vec<bool> = &raw.has;
        assert_eq!(flags.as_slice(), [true; 6]);
        assert_eq!(flags.capacity(), 6);
        assert_eq!(raw.slots.len(), 6);
    }
    let other = cases::Scalars::new();
    assert_ne!(unsafe { other.get_ptr(Private).raw().as_ref() }.has.as_ptr(),
               unsafe { message.get_ptr(Private).raw().as_ref() }.has.as_ptr());
    message.clear();
    assert_eq!(unsafe { message.get_ptr(Private).raw().as_ref() }.has.as_slice(), [false; 6]);
    drop(other);
    std::thread::spawn(move || {
        assert_eq!(message.id(), 0);
        drop(message);
        let m = cases::Scalars::new();
        assert_eq!(unsafe { m.get_ptr(Private).raw().as_ref() }.has.as_slice(), [false; 6]);
    }).join().unwrap();
    assert!(controls::Required::parse(&[16,1]).is_err());
    // Strict and partial calls must disagree on a present but incomplete child.
    assert!(controls::Parent::parse(&[10,2,16,1]).is_err());
    assert!(controls::Parent::parse_dont_enforce_required(&[10,2,16,1]).is_ok());
}
#[cfg(feature = "meter")]
fn cold_meter() {
    use protobuf::__internal::{Private, runtime::UpbGetMessagePtr};
    let _ = cases::Scalars::new();
    let rows = std::thread::spawn(|| {
        std::array::from_fn::<_,3,_>(|_| {
            let a = counting::snapshot();
            let m = cases::Scalars::parse(black_box(FULL)).unwrap();
            let during = counting::snapshot();
            let raw = unsafe { m.get_ptr(Private).raw().as_ref() };
            assert_eq!(raw.slots.len(), 6);
            assert_eq!(raw.has.len(), 6);
            assert_eq!(black_box(scalar(&m)), D);
            drop(m);
            let after = counting::snapshot();
            (during.requests-a.requests, during.requested_bytes-a.requested_bytes,
             after.live_bytes-a.live_bytes)
        })
    }).join().unwrap();
    println!("{rows:?}");
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    #[cfg(feature = "meter")]
    if args == ["cold"] { cold_meter(); return; }
    #[cfg(not(feature="meter"))]
    if args.first().map(String::as_str)==Some("cold") {
        let w=fixture(&args[1]);let (op,want)=operation(&args[1],&w);
        let start=cpu_ns();let result=black_box(op)(black_box(&w));let ns=cpu_ns()-start;
        assert_eq!(result,want);println!("1,{ns},{result}");return;
    }
    if args == ["verify"] {
        check_unordered_descriptors();
        for name in ["shuffled","repeated","unknown_first","sparse","live4","mixed","wide_id","wide_late","wide_reverse","wide_repeat","wide_unknown"] {
            let w=fixture(name);let (op,want)=operation(name,&w);run(op,&w,1,want);
        }
        verify_raw();
        verify();
        return;
    }
    if args.len() == 2 && args[0] == "wire" {
        use std::io::Write;
        std::io::stdout().write_all(&fixture(&args[1])).unwrap();
        return;
    }
    let [shape, count] = args.as_slice() else {
        panic!()
    };
    let n = count.parse().unwrap();
    let w = fixture(shape);
    let (op, want) = operation(shape, &w);
    run(op, &w, 1024, want);
    #[cfg(feature = "meter")]
    {
        let before = counting::snapshot();
        let sum = run(op, &w, n, want);
        let after = counting::snapshot();
        assert_eq!(before.live_bytes, after.live_bytes);
        println!(
            "{n},{},{},{},{sum}",
            after.requests - before.requests,
            after.requested_bytes - before.requested_bytes,
            after.frees - before.frees
        );
    }
    #[cfg(not(feature = "meter"))]
    {
        let t = cpu_ns();
        let sum = run(op, &w, n, want);
        let cpu = cpu_ns() - t;
        println!("{n},{cpu},{sum}");
    }
}
