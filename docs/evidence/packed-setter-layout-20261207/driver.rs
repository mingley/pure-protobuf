#![allow(dead_code)]
use std::hint::black_box;
use std::time::Instant;
use pbrs::{Parse,Serialize};
use prost::Message;
mod p { include!(concat!(env!("OUT_DIR"),"/pbrs/codec_cases.rs")); }
mod r { include!(concat!(env!("OUT_DIR"),"/prost/cases.rs")); }
fn cpu()->u64 { let mut t=libc::timespec{tv_sec:0,tv_nsec:0}; assert_eq!(unsafe{libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID,&mut t)},0);t.tv_sec as u64*1_000_000_000+t.tv_nsec as u64 }
fn checked<const N:i64>() {
    assert_eq!(std::mem::size_of::<pbrs::rt::PackedI64>(),std::mem::size_of::<usize>());
    let expected:Vec<i64>=(0..N).collect(); let mut msg=p::Ids::new(); msg.set_ids(-3..0); let first=msg.serialize().unwrap(); let mut parsed=p::Ids::parse(&first).unwrap();
    parsed.set_ids(0..N); let wire=parsed.serialize().unwrap(); assert_eq!(r::Ids::decode(wire.as_slice()).unwrap().ids,expected);
    let mut again=p::Ids::parse(&wire).unwrap(); assert_eq!(again.ids().iter().collect::<Vec<_>>(),expected);again.ids_mut().push(321);let mut plus=expected.clone();plus.push(321);assert_eq!(r::Ids::decode(again.serialize().unwrap().as_slice()).unwrap().ids,plus);

}
fn measure<F:FnMut()>(count:u32,mut f:F)->(u64,u128) {for _ in 0..2048{f()} let a=cpu();let w=Instant::now();for _ in 0..count{f()} (cpu()-a,w.elapsed().as_nanos())}
fn run<const N:i64>(variant:&str,op:&str,n:u32)->(u64,u128){
    checked::<N>();
    macro_rules! do_set { ($set:ident) => {match op{
        "range"=>measure(n,||{let mut m=p::Ids::new();m.$set(0..N);drop(black_box(m));}),
        "array"=>measure(n,||{let mut m=p::Ids::new();m.$set([0,1,2]);drop(black_box(m));}),
        "vec"=>measure(n,||{let mut m=p::Ids::new();m.$set(vec![0,1,2]);drop(black_box(m));}),
        "replace"=>measure(n,||{let mut m=p::Ids::new();m.$set(0..N);let _=black_box(&m);m.$set(0..N);drop(black_box(m));}),
        "parse"=>{let mut m=p::Ids::new();m.$set(0..N);let w=m.serialize().unwrap();measure(n,||{drop(black_box(p::Ids::parse(black_box(&w)).unwrap()));})},
        _=>panic!()}};}
    match variant {"pbrs"=>do_set!(set_ids),
        "prost"=>measure(n,||{drop(black_box(r::Ids{ids:(0..N).collect()}));}),_=>panic!()}
}
fn main(){ let v:Vec<String>=std::env::args().collect();let n=v[4].parse().unwrap();
macro_rules! run_n{($n:literal)=>{run::<$n>(&v[1],&v[3],n)};}
let (cpu,wall)=match v[2].as_str(){"0"=>run_n!(0),"1"=>run_n!(1),"3"=>run_n!(3),"16"=>run_n!(16),"256"=>run_n!(256),_=>panic!()}; println!("{cpu} {wall}");}
