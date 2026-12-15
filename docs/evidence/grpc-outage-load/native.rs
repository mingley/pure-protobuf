//! Replay the same open-loop unary schedule as peer.go and load.py.
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

async fn send(ch: &Channel, id: usize, timeout: Duration) -> i64 {
    let mut msg = HelloRequest::new();
    msg.set_name(format!("{id:02}"));
    let mut req = Request::new(msg);
    req.set_timeout(timeout);
    match ch.unary::<_, HelloReply>("/oracle.End/Probe", req).await {
        Ok(reply) => {
            assert_eq!(reply.get_ref().message().to_str().unwrap(), "ok");
            0
        }
        Err(status) => {
            match status.code() {
                Code::Unavailable => assert_eq!(status.message(), "outage"),
                Code::DeadlineExceeded | Code::ResourceExhausted => {}
                _ => panic!("{status:?}"),
            }
            status.code() as i64
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let mut channels = Vec::new();
    for _ in 0..args[3].parse::<usize>().unwrap() {
        let ch = Channel::connect(args[1].parse::<SocketAddr>().unwrap())
            .await
            .unwrap()
            .service_config(&args[2])
            .unwrap();
        channels.push(ch.max_encoding_message_size(4));
    }
    for id in [98, 99] {
        assert_eq!(
            send(&channels[id % channels.len()], id, Duration::from_secs(3)).await,
            0
        );
    }
    // Each tuple gives the offer offset, deadline budget and injected hold in µs, then wire ID.
    let plan: Vec<[u64; 4]> = args[4]
        .split(';')
        .map(|item| {
            item.split(',')
                .map(|v| v.parse().unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        })
        .collect();
    let mut rows = vec![[0i64; 4]; plan.len()];
    let mut calls = JoinSet::new();
    let start = Instant::now();
    let now = move || start.elapsed().as_micros() as i64;
    for (id, [offset, budget, hold, wire_id]) in plan.into_iter().enumerate() {
        let target = start + Duration::from_micros(offset);
        if target > Instant::now() {
            tokio::time::sleep_until(target.into()).await;
        }
        let ch = channels[id % channels.len()].clone();
        let queued = now();
        calls.spawn(async move {
            if hold > 0 {
                tokio::time::sleep(Duration::from_micros(hold)).await;
            }
            let deadline = target + Duration::from_micros(budget);
            let dispatch = now();
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return (id, [queued, -1, now(), -1]);
            }
            let code = send(&ch, wire_id as usize, remaining).await;
            (id, [queued, dispatch, now(), code])
        });
    }
    while let Some(result) = calls.join_next().await {
        let (id, row) = result.unwrap();
        rows[id] = row;
    }
    let total = channels
        .iter()
        .map(|ch| {
            let s = ch.retry_stats();
            assert_eq!((s.hedged_sends, s.transparent_retries), (0, 0));
            s.calls
        })
        .sum::<u64>();
    assert_eq!(
        total,
        2 + rows
            .iter()
            .filter(|r| r[1] >= 0 && r[3] != Code::ResourceExhausted as i64)
            .count() as u64
    );
    println!("{rows:?}");
}
