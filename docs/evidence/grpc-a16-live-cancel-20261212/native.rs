use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, Payload, VecSink};
use pbrs_grpc::testing::{
    StreamingInputCallRequest, StreamingOutputCallRequest, TestServiceClient,
};
use pbrs_grpc::{Call, Channel, Code, Request, StreamSender};
use std::net::SocketAddr;
use std::sync::Arc;

async fn wait_for_server(expected: &'static str) {
    tokio::task::spawn_blocking(move || {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        assert_eq!(line.trim(), expected);
    })
    .await
    .unwrap();
}

async fn finish<M, T>(sender: StreamSender<M>, mut call: Call<T>, local: bool) {
    let handle = call.handle();
    if local {
        // Go writes this line only after the handler's first Recv succeeds.
        tokio::select! {
            _ = &mut call => panic!("call ended before cancellation"),
            () = wait_for_server("received") => {}
        }
        assert!(!sender.is_closed());
        handle.cancel();
    }
    let status = call.await.err().expect("cancelled RPC");
    assert_eq!(status.code(), Code::Cancelled);
    assert_eq!(handle.is_cancelled(), local);
    if !local {
        assert_eq!(status.message(), "peer");
    }
    sender.closed().await;
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [addr, bidi, local] = args.as_slice() else {
        eprintln!("Use the Go driver to coordinate both peers: ./probe ./native");
        std::process::exit(2);
    };
    let addr: SocketAddr = addr.parse().unwrap();
    let bidi: bool = bidi.parse().unwrap();
    let local: bool = local.parse().unwrap();
    let sink = Arc::new(VecSink::new());
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").unwrap(), sink.clone());
    let client =
        TestServiceClient::new(Channel::connect(addr).await.unwrap().binary_logger(logger));
    if bidi {
        let (sender, call) = client.full_duplex_call(Request::new(()));
        sender
            .send(StreamingOutputCallRequest::new())
            .await
            .unwrap();
        finish(sender, call, local).await;
    } else {
        let (sender, call) = client.streaming_input_call(Request::new(()));
        sender.send(StreamingInputCallRequest::new()).await.unwrap();
        finish(sender, call, local).await;
    }

    if local {
        // Keep the channel alive until the handler observes cancellation.
        wait_for_server("cancelled").await;
    }
    drop(client);
    let records = sink.records();
    let events: Vec<_> = records.iter().map(|record| record.entry.event).collect();
    let last = if local {
        EventType::Cancel
    } else {
        EventType::ServerTrailer
    };
    assert_eq!(
        events,
        [EventType::ClientHeader, EventType::ClientMessage, last]
    );
    if local {
        assert!(records[2].entry.payload.is_none());
    } else {
        let Some(Payload::Trailer(trailer)) = &records[2].entry.payload else {
            panic!("missing peer trailer");
        };
        assert_eq!(trailer.status_code, 1);
        assert_eq!(trailer.status_message, "peer");
    }
    println!("bidi={bidi} local={local} code=Cancelled client-events={events:?}");
}
