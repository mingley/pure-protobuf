//! Native side of the supplemental A6 check in tests/interop/go/retry.

use pbrs_grpc::{
    Channel, Code, Payload, Request, SimpleRequest, Status, StreamingInputCallRequest,
    TestServiceClient,
};
use std::net::SocketAddr;
use std::time::Duration;

fn payload(body: &[u8]) -> Payload {
    let mut payload = Payload::new();
    payload.set_body(body);
    payload
}

async fn unary(client: &TestServiceClient, body: &[u8]) -> Result<(), Status> {
    let mut request = SimpleRequest::new();
    request.set_payload(payload(body));
    client.unary_call(Request::new(request)).await?;
    Ok(())
}

async fn upload(client: &TestServiceClient) -> Result<i32, Status> {
    let (sender, call) = client.streaming_input_call(Request::new(()));
    let send = async {
        for body in [b"left".as_slice(), b"", b"right"] {
            let mut message = StreamingInputCallRequest::new();
            if !body.is_empty() {
                message.set_payload(payload(body));
            }
            sender.send(message).await?;
        }
        sender.close();
        Ok::<(), Status>(())
    };
    let (response, ()) = tokio::try_join!(call, send)?;
    Ok(response.get_ref().aggregated_payload_size())
}

#[tokio::test]
#[ignore = "run (cd tests/interop/go && go run -mod=readonly ./retry)"]
async fn replay_and_throttle() -> Result<(), Box<dyn std::error::Error>> {
    let address: SocketAddr = std::env::var("PBRS_GO_RETRY_ADDR")?.parse()?;
    assert!(address.ip().is_loopback());
    let channel = Channel::connect(address)
        .await?
        .service_config(&std::env::var("PBRS_GO_RETRY_POLICY")?)?
        .stream_buffer(1)
        .timeout(Duration::from_secs(5));
    let client = TestServiceClient::new(channel.clone());
    let other = TestServiceClient::new(channel.clone());

    assert_eq!(upload(&client).await?, 9);
    let refused = unary(&client, b"stop").await;
    assert_eq!(refused.map_err(|s| s.code()), Err(Code::Unavailable));
    assert_eq!(channel.retry_stats().pushback_refusals, 1);

    // The refusal and this rejection debit the shared bucket from four to two.
    let suppressed = upload(&other).await;
    assert_eq!(suppressed.map_err(|s| s.code()), Err(Code::Unavailable));
    assert_eq!(channel.retry_stats().throttled, 1);
    unary(&client, b"ok").await?;
    unary(&client, b"ok").await?;
    assert_eq!(upload(&other).await?, 9);

    // Each message fits. The encoded payloads together need 8 + 0 + 9 bytes.
    let limited = TestServiceClient::new(channel.clone().max_encoding_message_size(16));
    let overflow = upload(&limited).await;
    assert_eq!(overflow.map_err(|s| s.code()), Err(Code::Unavailable));

    let stats = channel.retry_stats();
    assert_eq!(stats.calls, 7);
    assert_eq!(stats.policy_retries, 2);
    assert_eq!(stats.transparent_retries, 0);
    assert_eq!(stats.throttled, 1);
    assert_eq!(stats.committed_ok, 4);
    assert_eq!(stats.committed_err, 3);
    println!("A6 native client assertions passed");
    Ok(())
}
