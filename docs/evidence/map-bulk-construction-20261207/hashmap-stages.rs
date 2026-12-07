use pbrs::rt::LazyStr;
use pbrs::{Parse, Serialize};
use prost::Message;
use std::collections::HashMap;
use std::hint::black_box;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!("pbrs.rs");
}
#[allow(dead_code, unused)]
mod peer {
    include!("prost.rs");
}
include!("cpu.rs");

type App = HashMap<String, String>;
type Pairs = Vec<(LazyStr, LazyStr)>;
type Pipe = [Stage; 8];
const NAMES: [&str; 8] = [
    "input-clone",
    "convert",
    "set",
    "size",
    "out-alloc",
    "write",
    "drop-msg",
    "drop-out",
];
#[derive(Clone, Copy, Default)]
struct Stage {
    ns: u128,
    calls: u64,
    bytes: u64,
}
#[derive(Default)]
struct Slot {
    input: Option<App>,
    pairs: Option<Pairs>,
    pbrs: Option<native::Headers>,
    prost: Option<peer::Headers>,
    size: usize,
    out: Option<Vec<u8>>,
}
fn input(n: usize, width: usize, vwidth: usize) -> App {
    let mut pairs: Vec<_> = (0..n)
        .map(|i| {
            let mut k = format!("k{i:07}");
            k.extend(std::iter::repeat_n('x', width.saturating_sub(k.len())));
            let mut v = format!("v{i:07}");
            v.extend(std::iter::repeat_n('y', vwidth.saturating_sub(v.len())));
            (k, v)
        })
        .collect();
    let mut seed = 0x2dc9f79bdef5d339u64;
    for i in (1..n).rev() {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        pairs.swap(i, (seed >> 32) as usize % (i + 1));
    }
    pairs.into_iter().collect()
}
fn convert(map: App) -> Pairs {
    map.into_iter().map(|(k, v)| (k.into(), v.into())).collect()
}
fn assemble(pairs: Pairs) -> native::Headers {
    let mut msg = native::Headers::new();
    msg.set_h(pairs.into());
    msg
}
fn public_pbrs(src: &App) -> Vec<u8> {
    assemble(convert(src.clone())).serialize().unwrap()
}
fn from_borrowed(src: &App) -> Pairs {
    src.iter()
        .map(|(k, v)| (k.as_str().into(), v.as_str().into()))
        .collect()
}
fn public_borrowed(src: &App) -> Vec<u8> {
    assemble(from_borrowed(src)).serialize().unwrap()
}
fn public_prost(src: &App) -> Vec<u8> {
    peer::Headers { h: src.clone() }.encode_to_vec()
}
fn verify_source(src: &App, exact: bool) {
    let a = public_pbrs(src);
    let b = public_prost(src);
    assert_eq!(a, public_borrowed(src));
    if exact {
        assert_eq!(a, b);
    }
    for wire in [&a, &b] {
        assert_eq!(&peer::Headers::decode(wire.as_slice()).unwrap().h, src);
        let m = native::Headers::parse(wire).unwrap();
        assert_eq!(m.h().len(), src.len());
        for (k, v) in src {
            assert_eq!(m.h().get(k.as_str()).unwrap().as_bytes(), v.as_bytes());
        }
    }
    let m = assemble(convert(src.clone()));
    let p = peer::Headers { h: src.clone() };
    let mut x = Vec::with_capacity(m.serialized_len());
    let mut y = Vec::with_capacity(p.encoded_len());
    let init_a = x.as_ptr();
    let init_b = y.as_ptr();
    m.write_to(&mut x);
    p.encode_raw(&mut y);
    assert_eq!(init_a, x.as_ptr());
    assert_eq!(init_b, y.as_ptr());
    assert_eq!(x.len(), m.serialized_len());
    assert_eq!(y.len(), p.encoded_len());
    assert_eq!(x, a);
    assert_eq!(y, b);
}
fn verify() {
    for n in [0, 1, 8, 64, 512] {
        for (w, v) in [
            (8, 8),
            (23, 23),
            (24, 24),
            (96, 8),
            (115, 8),
            (116, 8),
            (127, 127),
            (128, 128),
            (8192, 8192),
        ] {
            verify_source(&input(n, w, v), true);
        }
    }
    verify_source(
        &[
            ("".into(), "".into()),
            ("non-empty".into(), "".into()),
            ("é".into(), "東京".into()),
        ]
        .into(),
        false,
    );
    println!(
        "verified generated public and staged output, readback in each codec, exact nondefault bytes, empty/default fields and output-buffer stability"
    );
}
#[inline(never)]
fn step<R>(dst: &mut Stage, f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "allocations")]
    count::start();
    let start = cpu_ns();
    let result = f();
    let elapsed = cpu_ns() - start;
    #[cfg(feature = "allocations")]
    {
        let (calls, bytes) = count::stop();
        dst.calls += calls;
        dst.bytes += bytes;
    }
    dst.ns += elapsed;
    result
}
fn stages(src: &App, name: &str, slots: &mut [Slot], out: &mut Pipe) {
    let native = name != "prost";
    if name == "pbrs-borrow" {
        step(&mut out[0], || {
            for _ in slots.iter() {
                black_box(src);
            }
        });
    } else {
        step(&mut out[0], || {
            for s in slots.iter_mut() {
                s.input = Some(black_box(src).clone());
            }
        });
    }
    if native {
        if name == "pbrs-borrow" {
            step(&mut out[1], || {
                for s in slots.iter_mut() {
                    s.pairs = Some(from_borrowed(black_box(src)));
                }
            });
        } else {
            step(&mut out[1], || {
                for s in slots.iter_mut() {
                    s.pairs = Some(convert(s.input.take().unwrap()));
                }
            });
        }
        step(&mut out[2], || {
            for s in slots.iter_mut() {
                s.pbrs = Some(assemble(s.pairs.take().unwrap()));
            }
        });
        step(&mut out[3], || {
            for s in slots.iter_mut() {
                s.size = black_box(s.pbrs.as_ref().unwrap()).serialized_len();
            }
        });
    } else {
        step(&mut out[1], || {
            for s in slots.iter_mut() {
                black_box(s.input.as_ref().unwrap());
            }
        });
        step(&mut out[2], || {
            for s in slots.iter_mut() {
                s.prost = Some(peer::Headers {
                    h: s.input.take().unwrap(),
                });
            }
        });
        step(&mut out[3], || {
            for s in slots.iter_mut() {
                s.size = black_box(s.prost.as_ref().unwrap()).encoded_len();
            }
        });
    }
    step(&mut out[4], || {
        for s in slots.iter_mut() {
            s.out = Some(Vec::with_capacity(s.size));
        }
    });
    if native {
        step(&mut out[5], || {
            for s in slots.iter_mut() {
                s.pbrs.as_ref().unwrap().write_to(s.out.as_mut().unwrap());
            }
        });
        step(&mut out[6], || {
            for s in slots.iter_mut() {
                drop(s.pbrs.take().unwrap());
            }
        });
    } else {
        step(&mut out[5], || {
            for s in slots.iter_mut() {
                s.prost
                    .as_ref()
                    .unwrap()
                    .encode_raw(s.out.as_mut().unwrap());
            }
        });
        step(&mut out[6], || {
            for s in slots.iter_mut() {
                drop(s.prost.take().unwrap());
            }
        });
    }
    step(&mut out[7], || {
        for s in slots.iter_mut() {
            let output = s.out.take().unwrap();
            black_box(&output);
            drop(output);
        }
    });
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args[1] == "verify" {
        verify();
        return;
    }
    let n = args[1].parse().unwrap();
    let width = args[2].parse().unwrap();
    let vwidth = args[3].parse().unwrap();
    let repeats: usize = args[4].parse().unwrap();
    let block: usize = args[5].parse().unwrap();
    let batch: usize = args[6].parse().unwrap();
    assert_eq!(repeats % batch, 0);
    let src = input(n, width, vwidth);
    verify_source(&src, true);
    let ops = [
        ("pbrs", public_pbrs as fn(&App) -> Vec<u8>),
        ("prost", public_prost as fn(&App) -> Vec<u8>),
        ("pbrs-borrow", public_borrowed as fn(&App) -> Vec<u8>),
    ];
    let mut slots: Vec<_> = (0..batch).map(|_| Slot::default()).collect();
    for j in 0..3 {
        let index = if block >= 3 {
            (block + 3 - j) % 3
        } else {
            (block + j) % 3
        };
        let (name, op) = ops[index];
        for _ in 0..8 {
            black_box(op(black_box(&src)));
        }
        let mut full = Stage::default();
        let bytes = step(&mut full, || {
            let mut total = 0;
            for _ in 0..repeats {
                total += black_box(op(black_box(&src))).len();
            }
            total
        });
        println!(
            "{name},public,{},{},{},{bytes}",
            full.ns, full.calls, full.bytes
        );
        if name != "pbrs-borrow" {
            let mut owned = Stage::default();
            for _ in 0..repeats / batch {
                for slot in &mut slots {
                    slot.input = Some(src.clone());
                }
                step(&mut owned, || {
                    for slot in &mut slots {
                        let map = black_box(slot.input.take().unwrap());
                        let output = if name == "pbrs" {
                            assemble(convert(map)).serialize().unwrap()
                        } else {
                            peer::Headers { h: map }.encode_to_vec()
                        };
                        black_box(output);
                    }
                });
            }
            println!(
                "{name},already-owned,{},{},{},{bytes}",
                owned.ns, owned.calls, owned.bytes
            );
        }
        let mut packet = Pipe::default();
        for _ in 0..repeats / batch {
            stages(&src, name, &mut slots, &mut packet);
        }
        for (i, stage) in packet.iter().enumerate() {
            println!(
                "{name},{},{},{},{},{bytes}",
                NAMES[i], stage.ns, stage.calls, stage.bytes
            );
        }
    }
}
