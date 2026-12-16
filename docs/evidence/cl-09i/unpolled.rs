// Add to a temporary copy of the SX client with the existing allocation counter.
// No executor, peer, network traffic, timing loop or driver state is needed.
use native::{BenchClient, Small};
use pbrs::{Parse, Serialize};
use pbrs_grpc::{Channel, Request};
use std::{hint::black_box, mem::size_of_val, net::SocketAddr, time::Duration};

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!(concat!(env!("OUT_DIR"), "/bench.rs"));
}

fn count_call<F, C: FnOnce() -> F>(prepare: impl Fn() -> C) -> (usize, u64, u64) {
    // The first call in this process can initialize thread-local state.
    drop(black_box(prepare()()));
    let mut first = None;
    for _ in 0..64 {
        let make_call = prepare();
        count::start();
        let call = black_box(make_call());
        let (requests, bytes) = count::stop();
        let result = (size_of_val(&call), requests, bytes);
        assert_eq!(*first.get_or_insert(result), result);
        drop(call);
    }
    first.unwrap()
}

fn main() {
    let wire = std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let input = Small::parse(&wire).unwrap();
    assert_eq!(input.serialize().unwrap(), wire);
    assert_eq!(wire.len(), 54);
    let channel = Channel::connect_lazy(SocketAddr::from(([127, 0, 0, 1], 1))).unwrap();
    let client = BenchClient::new(channel.clone());
    println!("wire_bytes timeout handle_bytes allocs requested_bytes");
    for value in [Small::new(), input] {
        for timeout in [false, true] {
            let request = || {
                let mut req = Request::new(value.clone());
                if timeout {
                    req.set_timeout(Duration::from_secs(1));
                }
                req
            };
            // Construct the envelopes outside the counter window.
            let generated = || {
                let req = request();
                || client.unary(req)
            };
            let direct = || {
                let req = request();
                || channel.unary::<Small, Small>("/bench.Bench/Unary", req)
            };
            let measured = count_call(generated);
            assert_eq!(measured, count_call(direct));
            let (handle, calls, bytes) = measured;
            println!(
                "{} {timeout} {handle} {calls} {bytes}",
                value.serialize().unwrap().len()
            );
        }
    }
}
