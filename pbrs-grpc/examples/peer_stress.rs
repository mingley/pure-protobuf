//! One end of the cross-language stress matrix in `scripts/grpc-peer-stress.py`.
//!
//! ```text
//! peer_stress serve PORT MODE        a TestService server
//! peer_stress call PORT MODE CASES   a TestService client, on one connection
//! peer_stress relay PORT TARGET MS   a TCP relay that logs connections
//! ```
//!
//! `MODE` is a comma-separated list, such as `tls,adaptive` or `streams=10`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::large_futures,
    clippy::panic,
    clippy::print_stdout,
    reason = "test tool"
)]

use pbrs_grpc::{
    ChannelConfig, ClientTls, Code, EchoStatus, Endpoint, Identity, InteropTestService, Payload,
    Request, ResponseParameters, ServerConfig, ServerTls, SimpleRequest, Status,
    StreamingInputCallRequest, StreamingOutputCallRequest, TestServiceClient, TestServiceServer,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

type Outcome = Result<(), String>;

const LIMIT: usize = 4 * 1024 * 1024;
const SIZES: [usize; 7] = [0, 1, 16 << 10, 64 << 10, 300 << 10, 1 << 20, LIMIT - 1024];

struct Mode(Vec<String>);

impl Mode {
    fn has(&self, name: &str) -> bool {
        self.0.iter().any(|part| part == name)
    }

    fn value(&self, name: &str) -> Option<u64> {
        self.0.iter().find_map(|part| {
            let (key, value) = part.split_once('=')?;
            (key == name).then(|| value.parse().expect("a number"))
        })
    }

    fn millis(&self, name: &str) -> Option<Duration> {
        self.value(name).map(Duration::from_millis)
    }
}

fn pem(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/tls_data/");
    std::fs::read(format!("{dir}{name}")).expect("test certificate")
}

fn body(size: usize) -> Payload {
    let mut payload = Payload::new();
    payload.set_body(vec![0_u8; size]);
    payload
}

fn sizes(count: usize, size: usize, interval_us: i32) -> StreamingOutputCallRequest {
    let mut request = StreamingOutputCallRequest::new();
    for _ in 0..count {
        let mut one = ResponseParameters::new();
        one.set_size(size as i32);
        one.set_interval_us(interval_us);
        request.response_parameters_mut().push(one);
    }
    request
}

fn upload(size: usize) -> StreamingInputCallRequest {
    let mut request = StreamingInputCallRequest::new();
    request.set_payload(body(size));
    request
}

fn failure(code: Code, message: &str) -> EchoStatus {
    let mut status = EchoStatus::new();
    status.set_code(code as i32);
    status.set_message(message);
    status
}

fn text(status: Status) -> String {
    format!("{:?} {} {status:?}", status.code(), status.message())
}

fn want<T>(result: Result<T, Status>, code: Code) -> Outcome {
    match result {
        Err(status) if status.code() == code => Ok(()),
        Err(status) => Err(format!("want {code:?}, got {status:?}")),
        Ok(_) => Err(format!("want {code:?}, got a reply")),
    }
}

fn check(what: &str, got: usize, want: usize) -> Outcome {
    if got == want {
        Ok(())
    } else {
        Err(format!("{what}: got {got}, want {want}"))
    }
}

async fn all(mut calls: JoinSet<Outcome>) -> Outcome {
    let mut failed = 0_usize;
    let mut first = None;
    let total = calls.len();
    while let Some(done) = calls.join_next().await {
        if let Err(error) = done.expect("call panicked") {
            failed += 1;
            first.get_or_insert(error);
        }
    }
    first.map_or(Ok(()), |error| {
        Err(format!("{failed} of {total} failed, first: {error}"))
    })
}

#[derive(Clone)]
struct Peer {
    client: Arc<TestServiceClient>,
    gzip: bool,
    scale: usize,
}

impl Peer {
    fn request<T>(&self, message: T) -> Request<T> {
        let mut request = Request::new(message);
        if self.gzip {
            request.set_compress(true);
        }
        request
    }

    async fn unary(&self, up: usize, down: usize) -> Outcome {
        let mut message = SimpleRequest::new();
        message.set_payload(body(up));
        message.set_response_size(down as i32);
        let reply = self
            .client
            .unary_call(self.request(message))
            .await
            .map_err(text)?;
        check("reply", reply.get_ref().payload().body().len(), down)
    }

    async fn upload(&self, count: usize, size: usize) -> Outcome {
        let (tx, call) = self.client.streaming_input_call(self.request(()));
        let send = async move {
            for _ in 0..count {
                if tx.send(upload(size)).await.is_err() {
                    break;
                }
            }
        };
        let ((), reply) = tokio::join!(send, call);
        let total = reply.map_err(text)?.into_inner().aggregated_payload_size();
        check("uploaded", total as usize, count * size)
    }

    async fn download(&self, count: usize, size: usize, pause: Duration) -> Outcome {
        let reply = self
            .client
            .streaming_output_call(self.request(sizes(count, size, 0)))
            .await
            .map_err(text)?;
        let mut stream = reply.into_inner();
        let mut got = 0;
        while let Some(message) = stream.message().await.map_err(text)? {
            check("message", message.payload().body().len(), size)?;
            got += 1;
            if !pause.is_zero() {
                tokio::time::sleep(pause).await;
            }
        }
        check("messages", got, count)
    }

    /// `count` requests that each ask for one reply. `lockstep` waits for it.
    async fn duplex(&self, count: usize, size: usize, lockstep: bool) -> Outcome {
        let (tx, call) = self.client.full_duplex_call(self.request(()));
        let (turn, mut turns) = tokio::sync::mpsc::unbounded_channel();
        let send = async move {
            for _ in 0..count {
                let mut message = sizes(1, size, 0);
                message.set_payload(body(size));
                if tx.send(message).await.is_err() {
                    break;
                }
                if lockstep && turns.recv().await.is_none() {
                    break;
                }
            }
        };
        let receive = async move {
            let mut stream = call.await.map_err(text)?.into_inner();
            let mut got = 0;
            while let Some(message) = stream.message().await.map_err(text)? {
                check("message", message.payload().body().len(), size)?;
                got += 1;
                turn.send(()).ok();
            }
            check("messages", got, count)
        };
        let ((), result) = tokio::join!(send, receive);
        result
    }

    fn repeat<F>(&self, count: usize, call: impl Fn(Self, usize) -> F) -> JoinSet<Outcome>
    where
        F: Future<Output = Outcome> + Send + 'static,
    {
        let mut calls = JoinSet::new();
        for index in 0..count {
            calls.spawn(call(self.clone(), index));
        }
        calls
    }

    async fn run(self, case: &str) -> Outcome {
        let scale = self.scale;
        match case {
            "sizes" => {
                for size in SIZES {
                    self.unary(size, size)
                        .await
                        .map_err(|e| format!("unary {size}: {e}"))?;
                    self.upload(3, size)
                        .await
                        .map_err(|e| format!("upload {size}: {e}"))?;
                    self.download(3, size, Duration::ZERO)
                        .await
                        .map_err(|e| format!("download {size}: {e}"))?;
                    self.duplex(3, size, true)
                        .await
                        .map_err(|e| format!("lockstep {size}: {e}"))?;
                    self.duplex(3, size, false)
                        .await
                        .map_err(|e| format!("duplex {size}: {e}"))?;
                }
                Ok(())
            }
            "over_limit" => self.over_limit().await,
            "many_unary" => {
                all(self.repeat(1000 * scale, |peer, _| async move {
                    peer.unary(100, 1000).await
                }))
                .await
            }
            "many_large" => {
                all(self.repeat(60 * scale, |peer, index| async move {
                    peer.unary(SIZES[index % 6], SIZES[(index + 3) % 6]).await
                }))
                .await
            }
            "many_streams" => {
                all(self.repeat(100 * scale, |peer, index| async move {
                    match index % 3 {
                        0 => peer.upload(20, 10_000).await,
                        1 => peer.download(20, 10_000, Duration::ZERO).await,
                        _ => peer.duplex(20, 10_000, index % 2 == 0).await,
                    }
                }))
                .await
            }
            "long_download" => self.download(20_000 * scale, 1000, Duration::ZERO).await,
            "long_upload" => self.upload(20_000 * scale, 1000).await,
            "long_duplex" => self.duplex(5_000 * scale, 2000, false).await,
            "bulk_download" => self.download(100 * scale, 1 << 20, Duration::ZERO).await,
            "bulk_upload" => self.upload(100 * scale, 1 << 20).await,
            "bulk_duplex" => self.duplex(200 * scale, 64 << 10, false).await,
            "slow_reader" => {
                let mut calls = self.repeat(4, |peer, _| async move {
                    peer.download(60, 60_000, Duration::from_millis(20)).await
                });
                let peer = self.clone();
                calls.spawn(async move {
                    for _ in 0..50 {
                        peer.unary(1000, 20_000).await?;
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    Ok(())
                });
                all(calls).await
            }
            // Everything has arrived long before the last message is read.
            "slow_tail" => {
                self.download(60, 1000, Duration::from_millis(40)).await?;
                self.download(40, 50_000, Duration::from_millis(40)).await
            }
            "stalled_reader" => self.stalled_reader().await,
            "cancel" => self.cancel().await,
            "deadline" => self.deadline().await,
            "early_status" => self.early_status().await,
            "metadata" => self.metadata().await,
            "idle" => {
                for _ in 0..4 {
                    self.unary(100, 100_000).await?;
                    tokio::time::sleep(Duration::from_millis(700)).await;
                }
                Ok(())
            }
            "steady" => {
                // Runs long enough to meet several connection ages.
                let until = Instant::now() + Duration::from_secs(2 * scale as u64);
                all(self.repeat(32, |peer, index| async move {
                    while Instant::now() < until {
                        if index % 4 == 0 {
                            peer.duplex(5, 5_000, true).await?;
                        } else {
                            peer.unary(100, 10_000).await?;
                        }
                    }
                    Ok(())
                }))
                .await
            }
            "drain" => self.drain().await,
            other => Err(format!("unknown case {other}")),
        }
    }

    async fn over_limit(&self) -> Outcome {
        let mut message = SimpleRequest::new();
        message.set_payload(body(LIMIT + 1));
        want(
            self.client.unary_call(self.request(message)).await,
            Code::ResourceExhausted,
        )
        .map_err(|e| format!("request: {e}"))?;
        let mut message = SimpleRequest::new();
        message.set_response_size(LIMIT as i32);
        want(
            self.client.unary_call(self.request(message)).await,
            Code::ResourceExhausted,
        )
        .map_err(|e| format!("reply: {e}"))?;
        // Keeps sending after the refused message.
        for _ in 0..5 {
            let (tx, call) = self.client.streaming_input_call(self.request(()));
            let send = async move {
                for size in [LIMIT + 1].into_iter().chain([100_000; 100]) {
                    if tx.send(upload(size)).await.is_err() {
                        break;
                    }
                }
            };
            let ((), reply) = tokio::join!(send, call);
            want(reply, Code::ResourceExhausted).map_err(|e| format!("upload: {e}"))?;
        }
        let result = async {
            let reply = self
                .client
                .streaming_output_call(self.request(sizes(3, LIMIT, 0)))
                .await?;
            reply.into_inner().message().await
        };
        want(result.await, Code::ResourceExhausted).map_err(|e| format!("download: {e}"))?;
        self.unary(1, 1).await
    }

    /// Streams that nobody reads must not hold up other calls for long.
    async fn stalled_reader(&self) -> Outcome {
        let mut held = Vec::new();
        for _ in 0..3 {
            let reply = self
                .client
                .streaming_output_call(self.request(sizes(200, 10_000, 0)))
                .await
                .map_err(text)?;
            held.push(reply.into_inner());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        for _ in 0..20 {
            tokio::time::timeout(Duration::from_secs(5), self.unary(1000, 1000))
                .await
                .map_err(|_| "a call waits for streams that nobody reads")??;
        }
        for mut stream in held {
            let mut got = 0;
            while stream.message().await.map_err(text)?.is_some() {
                got += 1;
            }
            check("messages", got, 200)?;
        }
        Ok(())
    }

    async fn cancel(&self) -> Outcome {
        for round in 0..3 * self.scale {
            all(self.repeat(100, move |peer, index| async move {
                if index % 2 == 0 {
                    // Dropped at some point before, during or after the reply.
                    let wait = Duration::from_micros((index * 40 * round) as u64);
                    tokio::time::timeout(wait, peer.unary(100, 100_000))
                        .await
                        .ok();
                    return Ok(());
                }
                let (tx, call) = peer.client.full_duplex_call(peer.request(()));
                let handle = call.handle();
                tx.send(sizes(50, 10_000, 0)).await.map_err(text)?;
                let mut stream = call.await.map_err(text)?.into_inner();
                stream.message().await.map_err(text)?;
                handle.cancel();
                loop {
                    match stream.message().await {
                        Ok(Some(_)) => {}
                        Ok(None) => return Err("clean end after cancel".to_owned()),
                        Err(status) => return want(Err::<(), _>(status), Code::Cancelled),
                    }
                }
            }))
            .await?;
            self.unary(1, 1).await?;
        }
        Ok(())
    }

    async fn deadline(&self) -> Outcome {
        all(self.repeat(200, |peer, index| async move {
            let mut request = peer.request(sizes(2, 1000, 600_000));
            request.set_timeout(Duration::from_millis(1 + index as u64 % 100));
            let result = async {
                let reply = peer.client.streaming_output_call(request).await?;
                reply.into_inner().message().await
            };
            want(result.await, Code::DeadlineExceeded)
        }))
        .await?;
        self.unary(1, 1).await
    }

    /// The server ends the call while the client still sends.
    async fn early_status(&self) -> Outcome {
        all(self.repeat(50, |peer, _| async move {
            let (tx, call) = peer.client.full_duplex_call(peer.request(()));
            let send = async move {
                let mut first = sizes(1, 1000, 0);
                first.set_payload(body(1000));
                tx.send(first).await.ok();
                let mut last = StreamingOutputCallRequest::new();
                last.set_response_status(failure(Code::FailedPrecondition, "stop"));
                tx.send(last).await.ok();
                for _ in 0..1000 {
                    let mut more = StreamingOutputCallRequest::new();
                    more.set_payload(body(20_000));
                    if tx.send(more).await.is_err() {
                        return Ok(());
                    }
                }
                // Compressed, all of it fits in the flow-control window.
                if peer.gzip {
                    return Ok(());
                }
                Err("sent everything to a finished call".to_owned())
            };
            let receive = async move {
                let mut stream = call.await.map_err(text)?.into_inner();
                let first = stream.message().await.map_err(text)?;
                first.ok_or("no reply before the status")?;
                want(stream.message().await, Code::FailedPrecondition)
            };
            let (sent, received) = tokio::join!(send, receive);
            received.and(sent)
        }))
        .await?;
        let (tx, call) = self.client.full_duplex_call(self.request(()));
        tx.close();
        let mut stream = call.await.map_err(text)?.into_inner();
        if stream.message().await.map_err(text)?.is_some() {
            return Err("a reply to an empty stream".to_owned());
        }
        self.unary(1, 1).await
    }

    async fn metadata(&self) -> Outcome {
        for size in [0, 1, 1000, 6000] {
            let mut message = SimpleRequest::new();
            message.set_response_size(10);
            let mut request = self.request(message);
            let value = "v".repeat(size);
            let binary = vec![0xfe; size / 8];
            request
                .metadata_mut()
                .insert("x-grpc-test-echo-initial", &value)
                .map_err(text)?;
            request
                .metadata_mut()
                .insert_bin("x-grpc-test-echo-trailing-bin", &binary)
                .map_err(text)?;
            let reply = self.client.unary_call(request).await.map_err(text)?;
            if reply.metadata().get("x-grpc-test-echo-initial") != Some(&value) {
                return Err(format!("initial metadata of {size} bytes"));
            }
            if reply
                .trailers()
                .get_bin("x-grpc-test-echo-trailing-bin")
                .as_ref()
                != Some(&binary)
            {
                return Err(format!("trailing metadata of {} bytes", size / 8));
            }
        }
        // Above the default limits. The call fails and the connection stays.
        let mut request = self.request(SimpleRequest::new());
        request
            .metadata_mut()
            .insert("x-grpc-test-echo-initial", "v".repeat(30_000))
            .map_err(text)?;
        let huge = self.client.unary_call(request).await;
        println!("  huge metadata: {:?}", huge.err().map(|e| e.code()));
        let message =
            "\t\ntest with whitespace\r\nand Unicode BMP \u{263a} and non-BMP \u{1f608}\t\n";
        let long = message.repeat(20);
        for message in [message, &long] {
            let mut request = SimpleRequest::new();
            request.set_response_status(failure(Code::Aborted, message));
            match self.client.unary_call(self.request(request)).await {
                Err(status) if status.code() == Code::Aborted && status.message() == message => {}
                other => return Err(format!("status message: {:?}", other.err())),
            }
        }
        self.unary(1, 1).await
    }

    async fn drain(&self) -> Outcome {
        let calls = self.repeat(20, |peer, _| async move {
            let reply = peer
                .client
                .streaming_output_call(peer.request(sizes(50, 5000, 20_000)))
                .await
                .map_err(text)?;
            let mut stream = reply.into_inner();
            let mut got = 0;
            while stream.message().await.map_err(text)?.is_some() {
                got += 1;
            }
            check("messages", got, 50)
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        // The driver now stops the server.
        println!("READY");
        all(calls).await
    }
}

async fn call(port: u16, mode: &Mode, cases: &str) -> bool {
    let mut config = ChannelConfig::new()
        .adaptive_window(mode.has("adaptive"))
        .send_compressed(mode.has("gzip"));
    if let Some(interval) = mode.millis("ping") {
        config = config.keep_alive_interval(interval);
    }
    let scheme = if mode.has("tls") { "https" } else { "http" };
    let mut endpoint = Endpoint::from_shared(format!("{scheme}://127.0.0.1:{port}"))
        .expect("endpoint")
        .with_config(config);
    if mode.has("tls") {
        let tls = ClientTls::ca("localhost", pem("ca.crt")).expect("CA");
        endpoint = endpoint.tls_config(tls).expect("TLS");
    }
    let channel = endpoint.connect().await.expect("connect");
    let peer = Peer {
        client: Arc::new(TestServiceClient::new(channel)),
        gzip: mode.has("gzip"),
        scale: mode.value("scale").unwrap_or(1) as usize,
    };
    let mut passed = true;
    for case in cases.split(',') {
        let start = Instant::now();
        let limit = Duration::from_secs(mode.value("limit").unwrap_or(60));
        let result = tokio::time::timeout(limit, peer.clone().run(case))
            .await
            .unwrap_or_else(|_| Err("HANG".to_owned()));
        let took = start.elapsed().as_millis();
        match result {
            Ok(()) => println!("ok {case} {took} ms"),
            Err(error) => {
                println!("FAIL {case} {took} ms: {error}");
                passed = false;
            }
        }
    }
    passed
}

async fn serve(port: u16, mode: &Mode) -> Result<(), Status> {
    let mut config = ServerConfig::new()
        .adaptive_window(mode.has("adaptive"))
        .send_compressed(mode.has("gzip"));
    if let Some(interval) = mode.millis("ping") {
        config = config.keep_alive_interval(interval);
    }
    if let Some(interval) = mode.millis("permit") {
        config = config.permit_keep_alive_time(interval);
    }
    if let Some(age) = mode.millis("age") {
        config = config.max_connection_age(age);
    }
    if let Some(streams) = mode.value("streams") {
        config = config.max_concurrent_streams(streams as u32);
    }
    let server = TestServiceServer::new(InteropTestService).config(config);
    let listener = TcpListener::bind(("127.0.0.1", port)).await.expect("bind");
    let mut term =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
    let shutdown = async move {
        term.recv().await;
    };
    if mode.has("tls") {
        let identity = Identity::from_pem(pem("server.crt"), pem("server.key"))?;
        let tls = ServerTls::new(identity)?;
        server
            .serve_tls_with_shutdown(listener, shutdown, tls)
            .await
    } else {
        server.serve_with_shutdown(listener, shutdown).await
    }
}

/// Prints each GOAWAY it finds in plaintext HTTP/2.
struct Frames {
    skip: usize,
    head: Vec<u8>,
    who: String,
}

impl Frames {
    fn read(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let skipped = self.skip.min(bytes.len());
            self.skip -= skipped;
            bytes = &bytes[skipped..];
            let need = match self.head.get(..4) {
                Some(&[a, b, c, 7]) => {
                    9 + (usize::from(a) << 16 | usize::from(b) << 8 | usize::from(c))
                }
                _ => 9,
            };
            let take = (need - self.head.len()).min(bytes.len());
            self.head.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.head.len() < need {
                continue;
            }
            if self.head[3] != 7 {
                self.skip = usize::from(self.head[0]) << 16
                    | usize::from(self.head[1]) << 8
                    | usize::from(self.head[2]);
                self.head.clear();
            } else if need > 9 && self.head.len() == need {
                let code = u32::from_be_bytes(self.head[13..17].try_into().unwrap());
                let last = u32::from_be_bytes(self.head[9..13].try_into().unwrap());
                let why = String::from_utf8_lossy(&self.head[17..]).into_owned();
                println!("{} GOAWAY code={code} last={last} {why:?}", self.who);
                self.head.clear();
            }
        }
    }
}

async fn copy(
    mut from: impl tokio::io::AsyncRead + Unpin,
    mut to: impl tokio::io::AsyncWrite + Unpin + Send + 'static,
    delay: Duration,
    mut frames: Option<Frames>,
) {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(Instant, Vec<u8>)>(4096);
    let write = tokio::spawn(async move {
        while let Some((at, bytes)) = rx.recv().await {
            if !delay.is_zero() {
                tokio::time::sleep_until(at.into()).await;
            }
            if to.write_all(&bytes).await.is_err() {
                return;
            }
        }
        to.shutdown().await.ok();
    });
    let mut buffer = vec![0; 256 << 10];
    while let Ok(n @ 1..) = from.read(&mut buffer).await {
        if let Some(frames) = &mut frames {
            frames.read(&buffer[..n]);
        }
        let item = (Instant::now() + delay, buffer[..n].to_vec());
        if tx.send(item).await.is_err() {
            break;
        }
    }
    drop(tx);
    write.await.ok();
}

async fn relay(port: u16, target: u16, delay: Duration, tls: bool) {
    static CONNECTIONS: AtomicU32 = AtomicU32::new(0);
    let listener = TcpListener::bind(("127.0.0.1", port)).await.expect("bind");
    loop {
        let (client, _) = listener.accept().await.expect("accept");
        tokio::spawn(async move {
            let Ok(server) = TcpStream::connect(("127.0.0.1", target)).await else {
                return;
            };
            let id = CONNECTIONS.fetch_add(1, Ordering::SeqCst);
            println!("connection {id}");
            client.set_nodelay(true).ok();
            server.set_nodelay(true).ok();
            let (client_in, client_out) = client.into_split();
            let (server_in, server_out) = server.into_split();
            let frames = |who: &str, skip| {
                (!tls).then(|| Frames {
                    skip,
                    head: Vec::new(),
                    who: format!("{id} {who}"),
                })
            };
            let up = copy(client_in, server_out, delay, frames("client", 24));
            let down = copy(server_in, client_out, delay, frames("server", 0));
            let up = async {
                up.await;
                println!("{id} client closed");
            };
            let down = async {
                down.await;
                println!("{id} server closed");
            };
            tokio::join!(up, down);
        });
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port = args[1].parse().expect("a port");
    let mode = |index: usize| {
        Mode(
            args[index]
                .split(',')
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        )
    };
    match args[0].as_str() {
        "serve" => serve(port, &mode(2)).await.expect("serve"),
        "call" => {
            if !call(port, &mode(2), &args[3]).await {
                std::process::exit(1);
            }
        }
        "relay" => {
            let mode = mode(3);
            let delay = mode.millis("delay").unwrap_or_default();
            relay(
                port,
                args[2].parse().expect("a port"),
                delay,
                mode.has("tls"),
            )
            .await;
        }
        other => panic!("unknown command {other}"),
    }
}
