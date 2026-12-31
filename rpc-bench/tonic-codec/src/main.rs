//! Tonic on both ends, with only the messages and their codec changing.
//!
//! ```text
//! tonic-codec-bench codec BLOCKS BLOCK_MS [FILTER...]
//! tonic-codec-bench step CODEC SHAPE STEP ITERATIONS
//! tonic-codec-bench rpc BLOCKS SECONDS [FILTER...]
//! tonic-codec-bench calls COUNT CODEC SHAPE [WRAPPER...]
//! tonic-codec-bench allocations COUNT
//! ```
//! A filter is a codec, a shape or a step. Filters of one kind add up.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    unsafe_code,
    missing_docs,
    reason = "benchmark"
)]

mod arms;
mod before;
mod codec;
mod data;
mod os;
mod pbrs_messages;
mod prost_messages;
mod rpc;

use arms::Method;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::Duration,
};

const CODECS: [&str; 6] = ["prost", "control", "fast", "pbrs", "before", "raw"];
const SHAPES: [&str; 5] = ["tiny", "typical", "list", "packed", "stream"];

fn kept(filters: &[String], kind: &[&str], value: &str) -> bool {
    let mut of_kind = filters
        .iter()
        .filter(|f| kind.contains(&f.as_str()))
        .peekable();
    of_kind.peek().is_none() || of_kind.any(|f| f == value)
}

struct ServerProcess {
    child: Child,
    address: String,
}
impl ServerProcess {
    fn start(wrapper: &[String]) -> Self {
        let binary = std::env::current_exe().expect("this binary");
        let mut command = match wrapper {
            [] => Command::new(&binary),
            [program, arguments @ ..] => {
                let mut command = Command::new(program);
                command.args(arguments).arg(&binary);
                command
            }
        };
        let mut child = command
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start server");
        let mut address = String::new();
        BufReader::new(child.stdout.take().expect("stdout"))
            .read_line(&mut address)
            .expect("server address");
        Self {
            child,
            address: address.trim().to_owned(),
        }
    }
    fn stop(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().expect("server exit").success());
    }
}

fn check<M: Method>() {
    // The sums must agree across codecs, or the arms do different work.
    let expected: Option<u64> = match M::CODEC {
        "raw" => None,
        _ => Some(match M::SHAPE {
            "tiny" => total::<arms::prost_arm::Tiny>(),
            "typical" => total::<arms::prost_arm::Typical>(),
            "list" => total::<arms::prost_arm::List>(),
            "packed" => total::<arms::prost_arm::Packed>(),
            _ => total::<arms::prost_arm::Stream>(),
        }),
    };
    if let Some(expected) = expected {
        assert_eq!(total::<M>(), expected, "{} {}", M::CODEC, M::SHAPE);
    }
}
fn total<M: Method>() -> u64 {
    (0..50)
        .map(|n| {
            let request = M::request(n);
            (0..M::REPLIES).fold(0, |sum: u64, i| {
                sum.wrapping_add(M::read(&M::reply(&request, i)))
            })
        })
        .fold(0, u64::wrapping_add)
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    for_each_method!(check());
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["serve"] => {
            if let Ok(cpus) = std::env::var("SERVER_CPUS") {
                os::pin(&cpus);
            }
            rpc::serve();
        }
        ["codec", blocks, block_ms, ..] => {
            os::pin("1");
            let filters = &arguments[3..];
            codec::run(
                blocks.parse().unwrap(),
                block_ms.parse().unwrap(),
                &|c, s, step| {
                    kept(filters, &CODECS, c)
                        && kept(filters, &SHAPES, s)
                        && kept(filters, &codec::STEPS, step)
                },
            );
        }
        ["step", codec, shape, step, iterations] => {
            fn go<M: Method>(codec: &str, shape: &str, step: &str, n: u64) {
                if M::CODEC == codec && M::SHAPE == shape {
                    let before = os::allocations();
                    codec::run_step::<M>(step, n);
                    let after = os::allocations();
                    println!(
                        "allocations {} bytes {}",
                        after.0 - before.0,
                        after.1 - before.1
                    );
                }
            }
            for_each_method!(go(codec, shape, step, iterations.parse().unwrap()));
        }
        ["rpc", blocks, seconds, ..] => {
            timed(
                blocks.parse().unwrap(),
                seconds.parse().unwrap(),
                &arguments[3..],
            );
        }
        ["calls", count, codec, shape, ..] => {
            fixed(count.parse().unwrap(), codec, shape, &arguments[4..]);
        }
        ["allocations", count] => allocations(count.parse().unwrap()),
        _ => panic!("see the usage at the top of main.rs"),
    }
}

fn client_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()
        .expect("runtime")
}

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name).map_or(default, |v| v.parse().expect("a number"))
}

/// Closed loop: IN_FLIGHT calls on CONNECTIONS connections, one server CPU.
fn timed(blocks: usize, seconds: f64, filters: &[String]) {
    // SAFETY: no other thread exists yet.
    unsafe { std::env::set_var("SERVER_CPUS", "0") };
    let server = ServerProcess::start(&[]);
    os::pin("1,2,3");
    client_runtime().block_on(async {
        let channels = rpc::connect(&server.address, setting("CONNECTIONS", 16)).await;
        let mut load = rpc::Load {
            channels,
            in_flight: setting("IN_FLIGHT", 256),
            time: Duration::from_millis(300),
            calls: None,
        };
        let cells: Vec<_> = rpc::cells()
            .into_iter()
            .filter(|c| kept(filters, &CODECS, c.codec) && kept(filters, &SHAPES, c.shape))
            .collect();
        for cell in &cells {
            let _ = (cell.run)(&load).await;
        }
        load.time = Duration::from_secs_f64(seconds);
        println!("block,shape,codec,rps,server_us,client_us,p50_us,p99_us,server_busy");
        // Lets several short runs continue one rotation of the codecs.
        let first = setting("FIRST_BLOCK", 0);
        for block in first..first + blocks {
            for shape in SHAPES {
                let mut order: Vec<_> = cells.iter().filter(|c| c.shape == shape).collect();
                if order.is_empty() {
                    continue;
                }
                let turn = block / 2 % order.len();
                order.rotate_left(turn);
                if block % 2 == 1 {
                    order.reverse();
                }
                for cell in order {
                    let before = (
                        os::cpu_nanos(server.child.id()),
                        os::cpu_nanos(std::process::id()),
                    );
                    let out = (cell.run)(&load).await;
                    let after = (
                        os::cpu_nanos(server.child.id()),
                        os::cpu_nanos(std::process::id()),
                    );
                    let calls = out.calls as f64;
                    let server_ns = (after.0 - before.0) as f64;
                    let at = |q: f64| {
                        f64::from(out.latencies[((out.latencies.len() - 1) as f64 * q) as usize])
                            / 1e3
                    };
                    println!(
                        "{block},{},{},{:.1},{:.3},{:.3},{:.1},{:.1},{:.3}",
                        cell.shape,
                        cell.codec,
                        calls / out.seconds,
                        server_ns / calls / 1e3,
                        (after.1 - before.1) as f64 / calls / 1e3,
                        at(0.5),
                        at(0.99),
                        server_ns / 1e9 / out.seconds,
                    );
                    std::hint::black_box(out.checksum);
                }
            }
        }
    });
    server.stop();
}

/// A set number of sequential calls, for instruction counts of the server.
fn fixed(count: u64, codec: &str, shape: &str, wrapper: &[String]) {
    let server = ServerProcess::start(wrapper);
    client_runtime().block_on(async {
        let load = rpc::Load {
            channels: rpc::connect(&server.address, 1).await,
            in_flight: 1,
            time: Duration::from_secs(3600),
            calls: Some(count),
        };
        let cells = rpc::cells();
        let cell = cells
            .iter()
            .find(|c| c.codec == codec && c.shape == shape)
            .expect("cell");
        let _ = (cell.run)(&load).await;
    });
    server.stop();
}

/// Allocation calls and bytes per call in the server and in the client.
fn allocations(count: u64) {
    assert!(
        cfg!(feature = "allocation-counts"),
        "build with allocation-counts"
    );
    let server = ServerProcess::start(&[]);
    client_runtime().block_on(async {
        let mut load = rpc::Load {
            channels: rpc::connect(&server.address, 1).await,
            in_flight: 1,
            time: Duration::from_secs(3600),
            calls: Some(200),
        };
        println!("shape,codec,server_allocations,server_bytes,client_allocations,client_bytes");
        for cell in rpc::cells() {
            load.calls = Some(200);
            let _ = (cell.run)(&load).await;
            load.calls = Some(count);
            let mut channel = load.channels[0].clone();
            let server_before = rpc::server_allocations(&mut channel).await;
            let client_before = os::allocations();
            let _ = (cell.run)(&load).await;
            let client_after = os::allocations();
            let server_after = rpc::server_allocations(&mut channel).await;
            let per = |after: u64, before: u64| (after - before) as f64 / count as f64;
            println!(
                "{},{},{:.2},{:.0},{:.2},{:.0}",
                cell.shape,
                cell.codec,
                per(server_after.0, server_before.0),
                per(server_after.1, server_before.1),
                per(client_after.0, client_before.0),
                per(client_after.1, client_before.1),
            );
        }
    });
    server.stop();
}
