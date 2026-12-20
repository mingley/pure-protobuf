//! RFC 9113 §§6.5 and 6.7 on a fresh connection, before any RPC.

use super::*;
use h2::Reason;

const FRAME_PING: u8 = 6;

#[derive(Debug, Eq, PartialEq)]
enum Reply {
    SettingsAck,
    Pong,
    GoAway(Reason),
}

async fn reply(peer: &mut RawH2) -> Reply {
    for _ in 0..8 {
        let (ty, flags, stream, payload) = peer.read_frame().await.expect("control frame");
        assert_eq!(stream, 0);
        match ty {
            FRAME_SETTINGS if flags & FLAG_ACK != 0 => {
                assert!(payload.is_empty());
                return Reply::SettingsAck;
            }
            FRAME_PING => {
                assert_ne!(flags & FLAG_ACK, 0);
                assert_eq!(payload, b"12345678");
                return Reply::Pong;
            }
            FRAME_GOAWAY => {
                assert!(payload.len() >= 8);
                assert_eq!(&payload[..4], &[0; 4], "unexpected last stream ID");
                let code = u32::from_be_bytes(payload[4..8].try_into().unwrap());
                assert_eq!(peer.tcp.read(&mut [0]).await.unwrap(), 0, "expected EOF");
                return Reply::GoAway(code.into());
            }
            8 => {} // Connection WINDOW_UPDATE.
            _ => panic!("unexpected frame type {ty} with flags {flags}"),
        }
    }
    panic!("no control reply");
}

async fn exchange(addr: SocketAddr, settings: &[u8], next: Option<Vec<u8>>) -> Reply {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut peer = RawH2 {
            tcp: TcpStream::connect(addr).await.unwrap(),
        };
        peer.write_all(H2_PREFACE).await;
        peer.write_all(&h2_frame(FRAME_SETTINGS, 0, 0, settings))
            .await;
        let (ty, flags, stream, _) = peer.read_frame().await.expect("server preface");
        assert_eq!((ty, flags & FLAG_ACK, stream), (FRAME_SETTINGS, 0, 0));
        if let Some(frame) = next {
            assert_eq!(reply(&mut peer).await, Reply::SettingsAck);
            peer.write_all(&frame).await;
        }
        reply(&mut peer).await
    })
    .await
    .expect("control exchange timed out")
}

#[tokio::test]
async fn max_frame_size_boundaries_and_valid_ping() {
    let (addr, _guard) = spawn_greeter_server(ServerConfig::new()).await;
    for (size, expected) in [
        (16_383u32, Reply::GoAway(Reason::PROTOCOL_ERROR)),
        (16_384, Reply::SettingsAck),
        (16_777_215, Reply::SettingsAck),
        (16_777_216, Reply::GoAway(Reason::PROTOCOL_ERROR)),
    ] {
        let mut settings = vec![0, 5];
        settings.extend_from_slice(&size.to_be_bytes());
        assert_eq!(exchange(addr, &settings, None).await, expected, "{size}");
    }
    let max_window = [0, 4, 127, 255, 255, 255];
    let ping = h2_frame(FRAME_PING, 0, 0, b"12345678");
    assert_eq!(exchange(addr, &max_window, Some(ping)).await, Reply::Pong);
    assert_accept_loop_still_serves(addr).await;
}

#[tokio::test]
async fn malformed_settings_and_ping_send_goaway_before_eof() {
    let (addr, _guard) = spawn_greeter_server(ServerConfig::new()).await;
    let oversized_window = [0, 4, 128, 0, 0, 0];
    let ack = h2_frame(FRAME_SETTINGS, FLAG_ACK, 0, &[0; 6]);
    let ping = h2_frame(FRAME_PING, 0, 0, b"1234567");
    assert_eq!(
        [
            exchange(addr, &[0; 5], None).await,
            exchange(addr, &oversized_window, None).await,
            exchange(addr, &[], Some(ack)).await,
            exchange(addr, &[], Some(ping)).await,
        ],
        [
            Reply::GoAway(Reason::FRAME_SIZE_ERROR),
            Reply::GoAway(Reason::FLOW_CONTROL_ERROR),
            Reply::GoAway(Reason::FRAME_SIZE_ERROR),
            Reply::GoAway(Reason::FRAME_SIZE_ERROR),
        ]
    );
    assert_accept_loop_still_serves(addr).await;
}
