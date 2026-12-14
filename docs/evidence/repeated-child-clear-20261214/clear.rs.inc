use pbrs::ClearAndParse;
use pbrs::rt::{Bytes, encode_len_field};
use std::sync::atomic::Ordering;

fn fixture(first: u32, second: u32, wide: bool, payload: usize) -> Bytes {
    let mut out = Vec::new();
    for seq in 1..=first + second {
        let note = if wide && seq == 5 {
            "x".repeat(124)
        } else {
            String::new()
        };
        let kid = r::Kid { seq, note }.encode_to_vec();
        if wide && seq == 5 {
            assert_eq!(kid.len(), 128);
        }
        encode_len_field(&mut out, 48, &kid);
        if payload != 0 && seq == first {
            encode_len_field(&mut out, 9, &vec![9; payload]);
        }
    }
    Bytes::from_owner(out)
}

struct Meter<'a> {
    label: &'a str,
    live: u64,
}

impl Meter<'_> {
    fn step<T>(&mut self, name: &str, f: impl FnOnce() -> T) -> T {
        count::start();
        let result = black_box(f());
        let (calls, bytes) = count::stop();
        let released = count::RELEASED.load(Ordering::SeqCst);
        self.live = (self.live + bytes).checked_sub(released).unwrap();
        println!(
            "{},{name},{calls},{bytes},{released},{}",
            self.label, self.live
        );
        result
    }
}

fn check<M>(
    label: &str,
    input: &Bytes,
    parse: impl Fn(Bytes) -> M,
    encode: impl Fn(&M) -> Vec<u8>,
    append: impl Fn(&mut M),
    merge: impl Fn(&mut M, Bytes),
    reset: impl Fn(&mut M),
) {
    // Keep the payload owner and oracle alive for the entire measurement.
    let mut oracle = r::Batch::decode(input.clone()).unwrap();
    let extra = Bytes::from_static(b"\x82\x03\x02\x08\x67");
    let mut meter = Meter { label, live: 0 };
    let mut batch = meter.step("parse", || parse(input.clone()));
    assert_eq!(encode(&batch), oracle.encode_to_vec());

    for (refill, push_step, merge_step) in [(false, "append", "merge"), (true, "refill", "remerge")]
    {
        if refill {
            meter.step("empty", || reset(&mut batch));
            oracle.high.clear();
            assert_eq!(encode(&batch), oracle.encode_to_vec());
        }
        meter.step(push_step, || append(&mut batch));
        oracle.high.push(r::Kid {
            seq: 101,
            ..Default::default()
        });
        assert_eq!(encode(&batch), oracle.encode_to_vec());
        meter.step(merge_step, || merge(&mut batch, extra.clone()));
        oracle.high.push(r::Kid {
            seq: 103,
            ..Default::default()
        });
        assert_eq!(encode(&batch), oracle.encode_to_vec());
    }
    meter.step("drop", || drop(batch));
    assert_eq!(meter.live, 0);
}

fn main() {
    println!("first,second,wide,payload,method,peer,step,calls,requested,released,live");
    for (first, second, wide, payload) in [
        (4, 0, false, 4096),
        (5, 0, false, 4096),
        (5, 0, false, 65536),
        (5, 10, false, 4096),
        (5, 16, false, 4096),
        (5, 16, true, 4096),
        (256, 0, false, 0),
    ] {
        let input = fixture(first, second, wide, payload);
        for method in ["clear", "replace"] {
            let id = format!("{first},{second},{wide},{payload},{method}");
            check(
                &format!("{id},pbrs"),
                &input,
                |b| p::Batch::parse_bytes(b).unwrap(),
                |m| m.serialize().unwrap(),
                |m| {
                    let mut kid = p::Kid::new();
                    kid.set_seq(101);
                    m.high_mut().push(kid);
                },
                |m, b| m.merge_from_bytes_shared(b).unwrap(),
                |m| {
                    if method == "clear" {
                        m.high_mut().clear()
                    } else {
                        m.set_high([])
                    }
                },
            );
            check(
                &format!("{id},prost"),
                &input,
                |b| r::Batch::decode(b).unwrap(),
                |m| m.encode_to_vec(),
                |m| {
                    m.high.push(r::Kid {
                        seq: 101,
                        ..Default::default()
                    })
                },
                |m, b| m.merge(b).unwrap(),
                |m| {
                    if method == "clear" {
                        m.high.clear()
                    } else {
                        m.high = Vec::new()
                    }
                },
            );
        }
    }
}
