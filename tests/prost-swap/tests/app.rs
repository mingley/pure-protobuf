//! Runs one application under both build crates, and each client against the
//! other's server.

use bytes::{Buf, BufMut};
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::{Code, Request, Status};

#[test]
fn only_the_crate_name_changes() {
    let theirs = include_str!("../app-prost/build.rs");
    let ours = include_str!("../app-fast/build.rs");
    assert_eq!(
        theirs.replace("tonic_prost_build", "protobuf_tonic_build"),
        ours
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn every_pairing_behaves_alike() {
    let prost = app_prost::serve().await.unwrap();
    let fast = app_fast::serve().await.unwrap();
    for gzip in [false, true] {
        let expected = app_prost::call(prost, gzip).await.unwrap();
        assert!(expected.len() > 14, "{expected:#?}");
        assert_eq!(expected[0].contains("gzip"), gzip);
        assert_eq!(app_fast::call(fast, gzip).await.unwrap(), expected);
        assert_eq!(app_fast::call(prost, gzip).await.unwrap(), expected);
        assert_eq!(app_prost::call(fast, gzip).await.unwrap(), expected);
    }
}

/// Sends bytes as they are, to reach the server's decoder with bad input.
#[derive(Clone, Default)]
struct Raw;

impl Codec for Raw {
    type Encode = Vec<u8>;
    type Decode = Vec<u8>;
    type Encoder = Self;
    type Decoder = Self;

    fn encoder(&mut self) -> Self {
        Self
    }

    fn decoder(&mut self) -> Self {
        Self
    }
}

impl Encoder for Raw {
    type Item = Vec<u8>;
    type Error = Status;

    fn encode(&mut self, item: Vec<u8>, buffer: &mut EncodeBuf<'_>) -> Result<(), Status> {
        buffer.put_slice(&item);
        Ok(())
    }
}

impl Decoder for Raw {
    type Item = Vec<u8>;
    type Error = Status;

    fn decode(&mut self, buffer: &mut DecodeBuf<'_>) -> Result<Option<Vec<u8>>, Status> {
        Ok(Some(buffer.copy_to_bytes(buffer.remaining()).to_vec()))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn malformed_requests_get_the_same_status() {
    let mut outcomes = Vec::new();
    for address in [
        app_prost::serve().await.unwrap(),
        app_fast::serve().await.unwrap(),
    ] {
        let channel = tonic::transport::Channel::from_shared(format!("http://{address}"))
            .unwrap()
            .connect()
            .await
            .unwrap();
        let mut grpc = tonic::client::Grpc::new(channel);
        let mut seen = Vec::new();
        for body in [
            &b"\x0a\x01A"[..],         // valid
            b"\x0a\x02A",              // cut
            b"\x0a\x01\xff",           // not UTF-8
            b"\x00",                   // tag zero
            b"\x08\x01\x0a\x01A",      // wrong wire type
            b"\x0a\x01A\xfa\x07\x01x", // unknown field
        ] {
            grpc.ready().await.unwrap();
            let mut request = Request::new(body.to_vec());
            request
                .metadata_mut()
                .insert("authorization", "Bearer let-me-in".parse().unwrap());
            let path = "/app.v1.Orders/Place".parse().unwrap();
            let reply = grpc.unary(request, path, Raw).await;
            seen.push(
                reply
                    .map(|reply| reply.into_inner())
                    .map_err(|status| status.code()),
            );
        }
        outcomes.push(seen);
    }
    assert_eq!(outcomes[0], outcomes[1]);
    assert_eq!(
        outcomes[0]
            .iter()
            .filter(|r| **r == Err(Code::Internal))
            .count(),
        4
    );
}
