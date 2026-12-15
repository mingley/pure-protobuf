//! One channel for all outage waves and the sequential recovery probes.
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request};
use std::{net::SocketAddr, time::Duration};
use tokio::task::JoinSet;

async fn call(channel: &Channel, id: usize) -> i32 {
    let mut msg = HelloRequest::new();
    msg.set_name(format!("{id:02}"));
    let mut req = Request::new(msg);
    req.set_timeout(Duration::from_secs(5));
    match channel
        .unary::<_, HelloReply>("/oracle.End/Probe", req)
        .await
    {
        Ok(reply) => {
            assert_eq!(reply.get_ref().message().to_str().unwrap(), "ok");
            Code::Ok as i32
        }
        Err(status) => {
            assert_eq!(status.code(), Code::Unavailable);
            assert_eq!(status.message(), "outage");
            status.code() as i32
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let channel = Channel::connect(args[1].parse::<SocketAddr>().unwrap())
        .await
        .unwrap()
        .service_config(&args[2])
        .unwrap();
    let mut codes = [-1; 45];
    for first in (0..32).step_by(8) {
        let mut wave = JoinSet::new();
        for id in first..first + 8 {
            let client = channel.clone();
            wave.spawn(async move { (id, call(&client, id).await) });
        }
        while let Some(result) = wave.join_next().await {
            let (id, code) = result.unwrap();
            codes[id] = code;
        }
    }
    for (id, code) in codes.iter_mut().enumerate().skip(32) {
        *code = call(&channel, id).await;
    }
    let stats = channel.retry_stats();
    assert_eq!(stats.calls, 45);
    assert_eq!(stats.hedged_sends, 0);
    assert_eq!(stats.transparent_retries, 0);
    assert_eq!(
        stats.committed_ok,
        codes.iter().filter(|&&c| c == 0).count() as u64
    );
    assert_eq!(stats.committed_err, stats.calls - stats.committed_ok);
    println!("{codes:?}");
    println!(
        "{} {} {}",
        stats.policy_retries, stats.throttled, stats.pushback_delays
    );
}
