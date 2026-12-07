use bytes::Bytes;
use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, Payload, VecSink};
use pbrs_grpc::hello::HelloReply;
use pbrs_grpc::{Channel, CodecMessage, Request, Status};
use std::{fmt::Write as _, net::SocketAddr, sync::Arc, time::Duration};

struct SplitName(bool);
impl CodecMessage for SplitName {
    fn encoded_len(&self) -> usize {
        if self.0 { 7 } else { 5 }
    }
    fn encode_payload<W: pbrs::WireOut>(&self, out: &mut W) -> Result<(), Status> {
        if self.0 {
            out.put_slice(b"\x0a\x05");
            out.put_shared(&Bytes::from_static(b"ab"));
            out.put_slice(b"cde");
        } else {
            out.put_slice(b"\x0a\x03one");
        }
        Ok(())
    }
    fn decode_payload(_: Bytes) -> Result<Self, Status> {
        Err(Status::unimplemented("outbound"))
    }
    fn empty() -> Self {
        Self(false)
    }
}
fn hex(bytes: &[u8]) -> String {
    let mut s = String::new();
    for b in bytes {
        write!(s, "{b:02x}").unwrap();
    }
    s
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let addr: SocketAddr = std::env::args().nth(1).unwrap().parse().unwrap();
    let channel = Channel::connect(addr).await.unwrap();
    for (cap, filter) in [("full", "*"), ("5", "*{m:5}"), ("0", "*{m:0}")] {
        for method in ["Upload", "UploadDeadline", "Echo"] {
            let sink = Arc::new(VecSink::new());
            let logger = BinaryLogger::new(BinaryLogFilter::parse(filter).unwrap(), sink.clone());
            let ch = channel.clone().binary_logger(logger);
            let result = if method != "Echo" {
                let mut req = Request::new(());
                let path = if method == "UploadDeadline" {
                    req.set_timeout(Duration::from_secs(5));
                    "/segment.Peer/UploadDeadline"
                } else {
                    "/segment.Peer/Upload"
                };
                let (tx, call) = ch.client_streaming::<SplitName, HelloReply>(path, req);
                tx.send(SplitName(false)).await.unwrap();
                tx.send(SplitName(true)).await.unwrap();
                tx.close();
                call.await
            } else {
                let mut req = Request::new(SplitName(true));
                req.set_timeout(Duration::from_secs(5));
                ch.unary::<SplitName, HelloReply>("/segment.Peer/Echo", req)
                    .await
            };
            assert_eq!(
                result.unwrap().get_ref().message().to_str().unwrap(),
                "peer"
            );
            for record in sink.records() {
                if let Some(Payload::Message(msg)) = &record.entry.payload {
                    let dir = match record.entry.event {
                        EventType::ServerMessage => "rx",
                        EventType::ClientMessage => "tx",
                        _ => panic!(),
                    };
                    println!(
                        "{cap}\t{method}\t{dir}\t{}\t{}\t{}\t{}",
                        msg.length,
                        hex(&msg.data),
                        record.entry.payload_truncated,
                        hex(&record.bytes)
                    );
                }
            }
        }
    }
}
