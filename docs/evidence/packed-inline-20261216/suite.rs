// A standalone text-size and correctness check. No timed operations.
use pbrs::{Parse, Serialize};
use std::hint::black_box;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod cases {
    include!(env!("GENERATED"));
}

#[inline(never)]
fn check<T: Parse + Serialize + PartialEq>(value: T) {
    let wire = black_box(&value).serialize().unwrap();
    let parsed = T::parse(black_box(&wire)).unwrap();
    assert!(parsed == value);
    assert_eq!(parsed.serialize().unwrap(), wire);
}

fn main() {
    use cases::*;
    let n = black_box(32_i64);
    let v: Vec<i64> = (0..n).collect();
    let mut m = Ids::new();
    m.set_ids(0..16);
    check(m);
    let mut m = Ids::new();
    m.set_ids(0..256);
    check(m);
    let mut m = Ids::new();
    m.set_ids(0..n);
    check(m);
    let mut m = Ids::new();
    m.set_ids(v.iter().copied());
    check(m.clone());
    let mut moved = Vec::with_capacity(90);
    moved.extend_from_slice(&v);
    m.set_ids(moved);
    assert!(m.ids().iter().eq(0..n));
    let old = m.serialize().unwrap();
    m.set_ids([i64::MIN, -1, 0, i64::MAX]);
    assert_ne!(old, m.serialize().unwrap());
    check(m);
    let mut m = Ids::parse(&old).unwrap();
    m.set_ids(v.into_iter().filter(|x| x % 2 == 0));
    assert!(m.ids().iter().eq((0..n).step_by(2)));
    check(m.clone());
    m.set_ids([]);
    assert!(m.serialize().unwrap().is_empty());
    check(m);
    unrelated();
}

#[inline(never)]
fn unrelated() {
    use cases::*;
    let mut r = Rpc::new();
    r.set_ids(0..8);
    r.set_method("Get");
    r.set_path("/items");
    r.set_id(99);
    r.tags_mut().push("tag");
    check(r);
    let mut t = Tags::new();
    t.set_tags(["first", "second"].map(pbrs::rt::LazyStr::from));
    check(t);
    let mut s = Scalars::new();
    s.set_seq(3);
    s.set_ok(true);
    s.set_status(1);
    s.set_ts(1700000000);
    s.set_lat(1.5);
    check(s);
    let mut b = Blob::new();
    b.set_payload(&[7_u8; 4096][..]);
    check(b);
    let mut e = Envelope::new();
    let mut meta = Meta::new();
    meta.set_id(11);
    meta.set_trace("test");
    e.set_meta(meta);
    e.set_body("body");
    check(e);
    let mut a = Name::new();
    a.set_name("hello");
    check(a);
}
