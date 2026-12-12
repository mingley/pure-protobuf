// Use the shipping TestAllTypesProto3 peers, fixture and allocation counter.
fn update_first(msg: &mut P, next: u32) {
    if msg.packed_fixed32().get(0).is_some_and(|old| old != next) {
        msg.packed_fixed32_mut().set(0, next);
    }
}

fn main() {
    println!("words,read_before_update,value,guarded,peer,calls,bytes");
    for n in [16, 4096] {
        let wire = expected(n);
        for read in [false, true] {
            for next in [0, u32::MAX] {
                let mut want = wire.clone();
                let offset = wire.len() - n as usize * 4;
                want[offset..offset + 4].copy_from_slice(&next.to_le_bytes());
                for guard in [false, true] {
                    let mut p = P::parse(&wire).unwrap();
                    let mut r = R::decode(wire.as_slice()).unwrap();
                    if read {
                        assert_eq!(black_box(&p).packed_fixed32().get(0), Some(0));
                        assert_eq!(black_box(&r).packed_fixed32.first(), Some(&0));
                    }
                    let mut out = Vec::with_capacity(wire.len());
                    count::start();
                    if guard {
                        update_first(black_box(&mut p), black_box(next));
                    } else {
                        black_box(&mut p)
                            .packed_fixed32_mut()
                            .set(0, black_box(next));
                    }
                    p.encode(&mut out).unwrap();
                    let (calls, bytes) = count::stop();
                    assert_eq!(out, want);
                    println!("{n},{read},{next},{guard},pbrs,{calls},{bytes}");

                    out.clear();
                    count::start();
                    let values = &mut black_box(&mut r).packed_fixed32;
                    let value = black_box(next);
                    if !guard || values.first().is_some_and(|&old| old != value) {
                        values[0] = value;
                    }
                    r.encode(&mut out).unwrap();
                    let (calls, bytes) = count::stop();
                    assert_eq!(out, want);
                    println!("{n},{read},{next},{guard},prost,{calls},{bytes}");
                }
            }
        }
    }
}
