//! An unmodified Tonic client may fill every stream the server advertises.
//! It sends a small request as non-final DATA, which spends the server's
//! small-DATA budget until a handler reads it.
#![cfg(feature = "tonic")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "bounded public server regression controls"
)]

mod common;

use pbrs_grpc::ServerConfig;
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};

const CALLS: usize = 250;
const ROUNDS: usize = 20;

/// Empty protobuf messages in both directions.
#[derive(Clone, Copy, Default)]
struct Empty;

impl Codec for Empty {
    type Encode = ();
    type Decode = ();
    type Encoder = Self;
    type Decoder = Self;
    fn encoder(&mut self) -> Self {
        Self
    }
    fn decoder(&mut self) -> Self {
        Self
    }
}

impl Encoder for Empty {
    type Item = ();
    type Error = tonic::Status;
    fn encode(&mut self, (): (), _: &mut EncodeBuf<'_>) -> Result<(), tonic::Status> {
        Ok(())
    }
}

impl Decoder for Empty {
    type Item = ();
    type Error = tonic::Status;
    fn decode(&mut self, source: &mut DecodeBuf<'_>) -> Result<Option<()>, tonic::Status> {
        bytes::Buf::advance(source, bytes::Buf::remaining(source));
        Ok(Some(()))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_server_answers_bursts_from_a_tonic_client() {
    let (addr, _guard) = common::spawn_greeter_server(ServerConfig::new()).await;
    let channel = tonic::transport::Endpoint::from_shared(format!("http://{addr}"))
        .unwrap()
        .connect()
        .await
        .expect("connect");
    let mut failures = Vec::new();
    for _ in 0..ROUNDS {
        let mut calls = tokio::task::JoinSet::new();
        for _ in 0..CALLS {
            let mut client = tonic::client::Grpc::new(channel.clone());
            calls.spawn(async move {
                client
                    .ready()
                    .await
                    .map_err(|error| tonic::Status::unavailable(error.to_string()))?;
                client
                    .unary(
                        tonic::Request::new(()),
                        http::uri::PathAndQuery::from_static("/helloworld.Greeter/SayHello"),
                        Empty,
                    )
                    .await
                    .map(drop)
            });
        }
        while let Some(call) = calls.join_next().await {
            failures.extend(call.expect("call task").err());
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} calls failed, first: {:?}",
        failures.len(),
        CALLS * ROUNDS,
        failures.first()
    );
}
