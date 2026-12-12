//! GF-04: A16 binary logging — filter, encoding, masking, caps, sinks.
//!
//! Format checks use `protoc --decode` with the repository's pinned gRPC
//! schema and its well-known imports when both the corpus and protoc are available.

#![allow(
    clippy::disallowed_methods,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unimplemented,
    unreachable_pub,
    reason = "integration tests"
)]

use pbrs_grpc::Metadata;
use pbrs_grpc::binlog::{
    Address, AddressType, BinaryLogFilter, BinaryLogger, Cap, ClientHeader, EventType,
    GrpcLogEntry, LogRecord, Logger, Payload, Rule, ServerHeader, Sink, Trailer, VecSink,
};
use pbrs_grpc::{Code, Status};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;

fn manifest_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A standalone crate may lack the repository corpus. With the corpus and
/// protoc installed, a decode error must fail the format check.
fn protoc_decode(bytes: &[u8]) -> Option<String> {
    let corpus = manifest_dir().join("../tests/frontend_corpus/proto");
    if !corpus.is_dir() {
        return None;
    }
    let grpc_proto = corpus.join("grpc");
    let protobuf_src = corpus.join("protobuf");
    let mut child = match Command::new("protoc")
        .arg(format!("--proto_path={}", grpc_proto.display()))
        .arg(format!("--proto_path={}", protobuf_src.display()))
        .arg("--decode=grpc.binarylog.v1.GrpcLogEntry")
        .arg("grpc/binlog/v1/binarylog.proto")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => panic!("starting protoc: {error}"),
    };
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "protoc: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8(output.stdout).unwrap())
}

#[test]
fn filter_examples_from_a16() {
    // `*` logs everything in full.
    let full = BinaryLogFilter::parse("*").expect("filter");
    assert_eq!(full.resolve("/Foo/Bar"), Some(Rule::full()));
    // `{h}` logs headers only.
    let h = BinaryLogFilter::parse("*{h}").expect("filter");
    assert_eq!(
        h.resolve("/Foo/Bar"),
        Some(Rule {
            headers: Some(Cap::Full),
            messages: None,
        })
    );
    // `{m:256}` logs capped messages only.
    let m = BinaryLogFilter::parse("*{m:256}").expect("filter");
    assert_eq!(
        m.resolve("/Foo/Bar"),
        Some(Rule {
            headers: None,
            messages: Some(Cap::Bytes(256)),
        })
    );
    // Empty logs nothing.
    let none = BinaryLogFilter::parse("").expect("filter");
    assert_eq!(none.resolve("/Foo/Bar"), None);
    let blank = BinaryLogFilter::parse("   ").expect("filter");
    assert_eq!(blank.resolve("/Foo/Bar"), None);
}

#[test]
fn filter_most_exact_match_wins() {
    let filter = BinaryLogFilter::parse("Foo/*{h},Foo/Bar{m:256}").expect("filter");
    assert_eq!(
        filter.resolve("/Foo/Bar"),
        Some(Rule {
            headers: None,
            messages: Some(Cap::Bytes(256)),
        })
    );
    assert_eq!(
        filter.resolve("/Foo/Baz"),
        Some(Rule {
            headers: Some(Cap::Full),
            messages: None,
        })
    );
    assert_eq!(filter.resolve("/Other/Bar"), None);
}

#[test]
fn filter_exclusion_disables_one_method() {
    let filter = BinaryLogFilter::parse("Foo/*,-Foo/Bar").expect("filter");
    assert_eq!(filter.resolve("/Foo/Bar"), None);
    assert!(filter.resolve("/Foo/Baz").is_some());
}

#[test]
fn filter_malformed_is_rejected() {
    for bad in [
        "*/Bar",                              // service wildcard with a method
        "Foo/*,*/Bar",                        // same, not first
        "-Foo/*",                             // negated wildcard
        "Foo/Bar,-Foo/Bar",                   // exact match plus negation
        "-Foo/Bar,-Foo/Bar",                  // double negation
        "Foo/Bar{h:1},Foo/Bar{m:1}",          // duplicate method, different configs
        "Foo/*{h},Foo/*{m}",                  // duplicate service
        "*,*{h}",                             // duplicate global
        "Foo/Bar,*",                          // global must come first
        "Foo/Bar{}",                          // empty config
        "Foo/Bar{h",                          // unbalanced brace
        "Foo/Bar{h}}",                        // unbalanced brace
        "Foo/Bar{m;h}",                       // wrong order
        "Foo/Bar{h;m;x}",                     // third clause
        "Foo/Bar{h:x}",                       // non-numeric cap
        "Foo/Bar{m:-1}",                      // negative cap
        "Foo/Bar{h:99999999999999999999999}", // overflowing cap
        "Foo",                                // no method
        "Foo/",                               // empty method
        "/Bar",                               // empty service
        "Foo/Bar/Baz",                        // nested
        "Foo/Bar,,Foo/Baz",                   // empty pattern
    ] {
        assert!(BinaryLogFilter::parse(bad).is_err(), "accepted: {bad:?}");
    }
}

#[test]
fn entry_minimal_golden_bytes() {
    // Hand-computed proto3 encoding: field 1 (empty Timestamp), call_id 1,
    // sequence 1, CANCEL, CLIENT.
    let entry = GrpcLogEntry {
        timestamp: std::time::UNIX_EPOCH,
        call_id: 1,
        sequence_id_within_call: 1,
        event: EventType::Cancel,
        logger: Logger::Client,
        payload: None,
        payload_truncated: false,
        peer: None,
    };
    assert_eq!(
        entry.encode(),
        vec![0x0A, 0x00, 0x10, 0x01, 0x18, 0x01, 0x20, 0x07, 0x28, 0x01]
    );
}

#[test]
fn entry_decodes_with_protoc() {
    let Some(text) = protoc_decode(
        &GrpcLogEntry {
            timestamp: std::time::UNIX_EPOCH + std::time::Duration::new(12, 34),
            call_id: 7,
            sequence_id_within_call: 3,
            event: EventType::ClientHeader,
            logger: Logger::Server,
            payload: Some(Payload::ClientHeader(ClientHeader {
                metadata: vec![("x-id".to_owned(), b"9".to_vec())],
                method_name: "/demo.Echo/Ping".to_owned(),
                authority: "example.com".to_owned(),
                timeout: Some(std::time::Duration::from_secs(2)),
            })),
            payload_truncated: true,
            peer: Some(Address {
                addr_type: AddressType::Ipv4,
                address: "192.0.2.1".to_owned(),
                ip_port: 443,
            }),
        }
        .encode(),
    ) else {
        eprintln!("skipping: protoc or vendored protos unavailable");
        return;
    };
    for needle in [
        "call_id: 7",
        "sequence_id_within_call: 3",
        "type: EVENT_TYPE_CLIENT_HEADER",
        "logger: LOGGER_SERVER",
        "method_name: \"/demo.Echo/Ping\"",
        "authority: \"example.com\"",
        "key: \"x-id\"",
        "payload_truncated: true",
        "address: \"192.0.2.1\"",
        "ip_port: 443",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
}

#[test]
fn trailer_decodes_with_protoc() {
    let status = Status::with_details(Code::NotFound, "missing thing", vec![1, 2, 3]);
    let sink = Arc::new(VecSink::new());
    let binlog = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
    let call = binlog
        .start_call("/demo.Echo/Ping", Logger::Client)
        .expect("logged");
    call.log_trailer(&Metadata::new(), &status);
    let records = sink.records();
    assert_eq!(records.len(), 1);
    let Some(text) = protoc_decode(&records[0].bytes) else {
        eprintln!("skipping: protoc or vendored protos unavailable");
        return;
    };
    for needle in [
        "type: EVENT_TYPE_SERVER_TRAILER",
        "status_code: 5",
        "status_message: \"missing thing\"",
        "status_details: \"\\001\\002\\003\"",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
}

#[test]
fn message_bytes_decode_with_protoc() {
    let sink = Arc::new(VecSink::new());
    let binlog = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
    let call = binlog
        .start_call("/demo.Echo/Ping", Logger::Server)
        .expect("logged");
    call.log_read(b"\x0a\x03abc");
    let records = sink.records();
    assert_eq!(records.len(), 1);
    assert!(matches!(
        records[0].entry.payload,
        Some(Payload::Message(_))
    ));
    let Some(text) = protoc_decode(&records[0].bytes) else {
        eprintln!("skipping: protoc or vendored protos unavailable");
        return;
    };
    for needle in [
        "type: EVENT_TYPE_CLIENT_MESSAGE",
        "logger: LOGGER_SERVER",
        "length: 5",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
}

fn logging_call(filter: &str, role: Logger) -> (Arc<VecSink>, pbrs_grpc::binlog::CallLogger) {
    let sink = Arc::new(VecSink::new());
    let binlog = BinaryLogger::new(
        BinaryLogFilter::parse(filter).expect("filter"),
        sink.clone(),
    );
    let call = binlog.start_call("/demo.Echo/Ping", role).expect("logged");
    (sink, call)
}

fn header_payload(entry: &GrpcLogEntry) -> Vec<(String, Vec<u8>)> {
    match entry.payload.as_ref().expect("payload") {
        Payload::ClientHeader(h) => h.metadata.clone(),
        Payload::ServerHeader(h) => h.metadata.clone(),
        Payload::Trailer(t) => t.metadata.clone(),
        Payload::Message(_) => panic!("expected headers, got message"),
    }
}

#[test]
fn server_masks_sensitive_and_omits_authorization() {
    let (sink, call) = logging_call("*", Logger::Server);
    let mut md = Metadata::new();
    md.insert("x-request-id", "abc").expect("insert");
    md.insert("authorization", "Bearer secret").expect("insert");
    md.insert("cookie", "session=1").expect("insert");
    md.insert_bin("x-trace-bin", [0xde, 0xad]).expect("insert");
    md.insert("x-token", "tok").expect("insert");
    md.mark_sensitive("x-request-id");
    call.log_client_header(&md, "/demo.Echo/Ping", "example.com", None);
    let entries = header_payload(&sink.records()[0].entry);
    let get = |key: &str| {
        entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(get("authorization"), None, "credential header omitted");
    assert_eq!(get("cookie").as_deref(), Some(b"[REDACTED]".as_slice()));
    assert_eq!(
        get("x-trace-bin").as_deref(),
        Some(b"[REDACTED]".as_slice())
    );
    assert_eq!(get("x-token").as_deref(), Some(b"[REDACTED]".as_slice()));
    assert_eq!(
        get("x-request-id").as_deref(),
        Some(b"[REDACTED]".as_slice()),
        "custom sensitive key masked"
    );
}

#[test]
fn client_omits_proxy_authorization_and_user_agent() {
    let (sink, call) = logging_call("*", Logger::Client);
    let mut md = Metadata::new();
    md.insert("authorization", "Bearer secret").expect("insert");
    md.insert("proxy-authorization", "Basic x").expect("insert");
    md.insert("user-agent", "smuggled").expect("insert");
    md.insert("x-ok", "yes").expect("insert");
    call.log_client_header(&md, "/demo.Echo/Ping", "example.com", None);
    let entries = header_payload(&sink.records()[0].entry);
    let keys: Vec<&str> = entries.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, vec!["x-ok"]);
}

#[test]
fn sensitive_opt_out_logs_raw_values() {
    let sink = Arc::new(VecSink::new());
    let binlog = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone())
        .allow_sensitive_values();
    let call = binlog
        .start_call("/demo.Echo/Ping", Logger::Server)
        .expect("logged");
    let mut md = Metadata::new();
    md.insert("cookie", "session=1").expect("insert");
    md.insert("authorization", "Bearer secret").expect("insert");
    call.log_client_header(&md, "/demo.Echo/Ping", "example.com", None);
    let entries = header_payload(&sink.records()[0].entry);
    let get = |key: &str| {
        entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(get("cookie").as_deref(), Some(b"session=1".as_slice()));
    assert_eq!(
        get("authorization"),
        None,
        "A16 omission is not consent-gated"
    );
}

#[test]
fn header_budget_fits_whole_pairs_and_restarts_for_each_event() {
    let mut md = Metadata::new();
    md.insert("authorization", "private").unwrap();
    for value in ["123456", "a", "bc", ""] {
        md.insert("x", value).unwrap();
    }
    let cases: &[(u8, &[&str])] = &[
        (0, &[]),
        (1, &[""]),
        (4, &["a", ""]),
        (5, &["a", "bc"]),
        (12, &["123456", "a", "bc"]),
        (13, &["123456", "a", "bc", ""]),
    ];
    for &(cap, expected) in cases {
        let (sink, call) = logging_call(&format!("*{{h:{cap}}}"), Logger::Client);
        call.log_client_header(&md, "/demo.Echo/Ping", "example.com", None);
        call.log_server_header(&md);
        call.log_trailer(&md, &Status::ok());
        let records = sink.records();
        assert_eq!(records.len(), 3);
        let pairs: Vec<_> = expected
            .iter()
            .map(|v| ("x".to_owned(), v.as_bytes().to_vec()))
            .collect();
        for record in records {
            assert_eq!(header_payload(&record.entry), pairs, "cap {cap}");
            assert_eq!(record.entry.payload_truncated, cap < 13, "cap {cap}");
        }
    }
}

#[test]
fn header_budget_counts_the_emitted_binary_or_mask_bytes() {
    let mut md = Metadata::new();
    md.insert_bin("x-bin", [0xff, 0]).unwrap();
    md.insert("a", "1").unwrap();
    for (raw, cap, include_binary, include_ascii) in [
        (true, 6, false, true),
        (true, 7, true, false),
        (true, 9, true, true),
        (false, 14, false, true),
        (false, 15, true, false),
        (false, 17, true, true),
    ] {
        let sink = Arc::new(VecSink::new());
        let filter = BinaryLogFilter::parse(&format!("*{{h:{cap}}}")).unwrap();
        let logger = BinaryLogger::new(filter, sink.clone());
        let logger = if raw {
            logger.allow_sensitive_values()
        } else {
            logger
        };
        let call = logger
            .start_call("/demo.Echo/Ping", Logger::Server)
            .unwrap();
        call.log_client_header(&md, "/demo.Echo/Ping", "example.com", None);
        let record = &sink.records()[0];
        let mut expected = Vec::new();
        if include_binary {
            let bytes: &[u8] = if raw { &[0xff, 0] } else { b"[REDACTED]" };
            expected.push(("x-bin".to_owned(), bytes.to_vec()));
        }
        if include_ascii {
            expected.push(("a".to_owned(), b"1".to_vec()));
        }
        assert_eq!(
            header_payload(&record.entry),
            expected,
            "raw {raw}, cap {cap}"
        );
        assert_eq!(
            record.entry.payload_truncated,
            !(include_binary && include_ascii)
        );
    }
}

#[test]
fn message_cap_keeps_full_length_and_flags() {
    let (sink, call) = logging_call("*{m:2}", Logger::Client);
    call.log_read(b"hello");
    let record = &sink.records()[0];
    assert!(record.entry.payload_truncated);
    match record.entry.payload.as_ref().expect("payload") {
        Payload::Message(m) => {
            assert_eq!(m.length, 5);
            assert_eq!(m.data, b"he");
        }
        other => panic!("expected message, got {other:?}"),
    }
}

#[test]
fn header_only_filter_skips_messages() {
    let (sink, call) = logging_call("*{h}", Logger::Server);
    call.log_read(b"hello");
    call.log_client_header(&Metadata::new(), "/demo.Echo/Ping", "example.com", None);
    let records = sink.records();
    assert_eq!(records.len(), 1);
    assert!(matches!(
        records[0].entry.payload,
        Some(Payload::ClientHeader(_))
    ));
}

#[test]
fn message_only_filter_skips_headers() {
    let (sink, call) = logging_call("*{m}", Logger::Server);
    call.log_read(b"hello");
    call.log_client_header(&Metadata::new(), "/demo.Echo/Ping", "example.com", None);
    let records = sink.records();
    assert_eq!(records.len(), 1);
    assert!(matches!(
        records[0].entry.payload,
        Some(Payload::Message(_))
    ));
}

#[test]
fn signals_emit_whenever_method_is_logged() {
    let (sink, call) = logging_call("*{m}", Logger::Client);
    call.log_half_close();
    call.log_cancel();
    let records = sink.records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].entry.event, EventType::ClientHalfClose);
    assert_eq!(records[1].entry.event, EventType::Cancel);
    assert_eq!(records[0].entry.sequence_id_within_call, 1);
    assert_eq!(records[1].entry.sequence_id_within_call, 2);
}

#[test]
fn call_ids_are_unique_and_nonzero() {
    let sink = Arc::new(VecSink::new());
    let binlog = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
    let a = binlog
        .start_call("/demo.Echo/Ping", Logger::Client)
        .expect("logged");
    let b = binlog
        .start_call("/demo.Echo/Ping", Logger::Client)
        .expect("logged");
    assert_ne!(a.call_id(), 0);
    assert_ne!(a.call_id(), b.call_id());
}

#[test]
fn excluded_method_logs_nothing() {
    let sink = Arc::new(VecSink::new());
    let binlog = BinaryLogger::new(
        BinaryLogFilter::parse("*,-demo.Echo/Ping").expect("filter"),
        sink.clone(),
    );
    assert!(
        binlog
            .start_call("/demo.Echo/Ping", Logger::Client)
            .is_none()
    );
    assert!(
        binlog
            .start_call("/demo.Echo/Pong", Logger::Client)
            .is_some()
    );
}

#[test]
fn server_peer_attaches_once_on_client_header() {
    let (sink, call) = logging_call("*", Logger::Server);
    call.set_peer("192.0.2.1:443".parse().expect("addr"));
    call.log_client_header(&Metadata::new(), "/demo.Echo/Ping", "example.com", None);
    call.log_server_header(&Metadata::new());
    let records = sink.records();
    assert_eq!(records.len(), 2);
    assert_eq!(
        records[0].entry.peer,
        Some(Address {
            addr_type: AddressType::Ipv4,
            address: "192.0.2.1".to_owned(),
            ip_port: 443,
        })
    );
    assert_eq!(records[1].entry.peer, None);
}

#[test]
fn client_peer_attaches_on_first_incoming_event() {
    let (sink, call) = logging_call("*", Logger::Client);
    call.set_peer("[2001:db8::1]:80".parse().expect("addr"));
    call.log_client_header(&Metadata::new(), "/demo.Echo/Ping", "example.com", None);
    call.log_server_header(&Metadata::new());
    call.log_trailer(&Metadata::new(), &Status::new(Code::Ok, ""));
    let records = sink.records();
    assert_eq!(records.len(), 3);
    assert_eq!(records[0].entry.peer, None);
    assert!(records[1].entry.peer.is_some());
    assert_eq!(
        records[1].entry.peer.as_ref().expect("peer").addr_type,
        AddressType::Ipv6
    );
    assert_eq!(records[2].entry.peer, None, "peer logged only once");
}

#[test]
fn client_trailers_only_trailer_carries_peer() {
    let (sink, call) = logging_call("*", Logger::Client);
    call.set_peer("192.0.2.1:443".parse().expect("addr"));
    call.log_trailer(&Metadata::new(), &Status::new(Code::Unavailable, "down"));
    let records = sink.records();
    assert_eq!(records.len(), 1);
    assert!(records[0].entry.peer.is_some());
}

#[test]
fn written_frames_strip_the_5_byte_prefix() {
    let (sink, call) = logging_call("*", Logger::Server);
    let mut frame = vec![0u8, 0, 0, 0, 3];
    frame.extend_from_slice(b"abc");
    call.log_written(&frame);
    let records = sink.records();
    assert_eq!(records[0].entry.event, EventType::ServerMessage);
    match records[0].entry.payload.as_ref().expect("payload") {
        Payload::Message(m) => {
            assert_eq!(m.length, 3);
            assert_eq!(m.data, b"abc");
        }
        other => panic!("expected message, got {other:?}"),
    }
}

#[test]
fn read_direction_depends_on_role() {
    let (sink, call) = logging_call("*", Logger::Client);
    call.log_read(b"abc");
    assert_eq!(sink.records()[0].entry.event, EventType::ServerMessage);
    let (sink, call) = logging_call("*", Logger::Server);
    call.log_written(b"abc");
    assert_eq!(sink.records()[0].entry.event, EventType::ServerMessage);
}

#[test]
fn file_sink_round_trips_length_delimited_records() {
    use pbrs_grpc::binlog::FileSink;
    let dir = std::env::temp_dir().join(format!("pbrs-binlog-{}", std::process::id()));
    let path = dir.join("log.bin");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let file_sink = FileSink::open(&path).expect("open");
    let record = LogRecord {
        entry: GrpcLogEntry {
            timestamp: std::time::UNIX_EPOCH,
            call_id: 1,
            sequence_id_within_call: 1,
            event: EventType::Cancel,
            logger: Logger::Client,
            payload: None,
            payload_truncated: false,
            peer: None,
        },
        bytes: vec![1, 2, 3, 4],
    };
    file_sink.emit(&record);
    file_sink.emit(&record);
    drop(file_sink);
    let bytes = std::fs::read(&path).expect("read");
    assert_eq!(bytes, vec![4, 1, 2, 3, 4, 4, 1, 2, 3, 4]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn unused_imports_anchor() {
    // Compile-time anchor: these names stay importable from the test harness.
    let _ = (EventType::Unknown, Logger::Unknown);
    let _ = ServerHeader { metadata: vec![] };
    let _ = Trailer {
        metadata: vec![],
        status_code: 0,
        status_message: String::new(),
        status_details: vec![],
    };
}

// ---- end-to-end: taps on the real client and server ----

use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Request, Response, Server, Streaming};

struct Echo;

impl Greeter for Echo {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let name = request
            .into_inner()
            .name()
            .to_str()
            .unwrap_or("")
            .to_string();
        let mut reply = HelloReply::new();
        reply.set_message(name);
        Ok(Response::new(reply))
    }

    async fn client_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let mut inbound = request.into_inner();
        let mut names = Vec::new();
        while let Some(msg) = inbound.message().await? {
            names.push(msg.name().to_str().unwrap_or("").to_string());
        }
        let mut reply = HelloReply::new();
        reply.set_message(names.join(","));
        Ok(Response::new(reply))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let name = request
            .into_inner()
            .name()
            .to_str()
            .unwrap_or("")
            .to_string();
        let (tx, rx) = Streaming::channel(4);
        drop(tokio::spawn(async move {
            for part in name.split(',') {
                let mut reply = HelloReply::new();
                reply.set_message(part.to_string());
                if tx.send(reply).await.is_err() {
                    break;
                }
            }
        }));
        Ok(Response::new(rx))
    }

    async fn stream_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, rx) = Streaming::channel(4);
        drop(tokio::spawn(async move {
            loop {
                match inbound.message().await {
                    Ok(Some(msg)) => {
                        let mut reply = HelloReply::new();
                        reply.set_message(msg.name().to_str().unwrap_or("").to_string());
                        if tx.send(reply).await.is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(status) => {
                        tx.fail(status).await;
                        break;
                    }
                }
            }
        }));
        Ok(Response::new(rx))
    }
}

struct Guard {
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn hello_request(name: &str) -> HelloRequest {
    let mut req = HelloRequest::new();
    req.set_name(name);
    req
}

/// One logged client/server pair sharing `filter`.
async fn logged_pair(filter: &str) -> (GreeterClient, Arc<VecSink>, Arc<VecSink>, Guard) {
    let client_sink = Arc::new(VecSink::new());
    let server_sink = Arc::new(VecSink::new());
    let client_log = BinaryLogger::new(
        BinaryLogFilter::parse(filter).expect("filter"),
        client_sink.clone(),
    );
    let server_log = BinaryLogger::new(
        BinaryLogFilter::parse(filter).expect("filter"),
        server_sink.clone(),
    );
    let listener = tokio::net::TcpListener::bind(std::net::SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let task = tokio::spawn(async move {
        Server::new(GreeterServer::new(Echo))
            .binary_logger(server_log)
            .serve_listener(listener)
            .await
            .ok();
    });
    let mut last = Status::unavailable("connect");
    for _ in 0..80 {
        match Channel::connect(addr).await {
            Ok(channel) => {
                let client = GreeterClient::new(channel.binary_logger(client_log));
                return (client, client_sink, server_sink, Guard { task });
            }
            Err(e) => {
                last = e;
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect to {addr}: {last}");
}

fn assert_client_peer(records: &[LogRecord], event: EventType, addr: std::net::SocketAddr) {
    let entries = records
        .iter()
        .filter_map(|r| r.entry.peer.as_ref().map(|peer| (r.entry.event, peer)))
        .collect::<Vec<_>>();
    assert_eq!(entries.len(), 1, "expected one client peer in {records:?}");
    let (observed_event, peer) = entries[0];
    assert_eq!(observed_event, event);
    assert_eq!(
        peer.addr_type,
        if addr.is_ipv4() {
            AddressType::Ipv4
        } else {
            AddressType::Ipv6
        }
    );
    assert_eq!(peer.address, addr.ip().to_string());
    assert_eq!(peer.ip_port, u32::from(addr.port()));
}

fn events_of(records: &[pbrs_grpc::binlog::LogRecord]) -> Vec<EventType> {
    records.iter().map(|r| r.entry.event).collect()
}

/// Every record shares one nonzero call id with 1-based sequence numbers.
fn assert_call_shape(records: &[pbrs_grpc::binlog::LogRecord], role: Logger) {
    assert!(!records.is_empty(), "expected records for {role:?}");
    let call_id = records[0].entry.call_id;
    assert_ne!(call_id, 0);
    for (i, record) in records.iter().enumerate() {
        assert_eq!(record.entry.call_id, call_id);
        assert_eq!(
            record.entry.sequence_id_within_call,
            i as u64 + 1,
            "sequence of {:?}",
            record.entry.event
        );
        assert_eq!(record.entry.logger, role);
        assert!(!record.entry.payload_truncated);
    }
}

fn message_data(records: &[pbrs_grpc::binlog::LogRecord], index: usize) -> Vec<u8> {
    match records[index].entry.payload.as_ref().expect("payload") {
        Payload::Message(m) => {
            assert_eq!(m.length as usize, m.data.len());
            m.data.clone()
        }
        other => panic!("expected message at {index}, got {other:?}"),
    }
}

#[tokio::test]
async fn server_captures_received_trace_values_even_at_zero_header_budget() {
    let sink = Arc::new(VecSink::new());
    let binlog = BinaryLogger::new(BinaryLogFilter::parse("*{h:0}").unwrap(), sink.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = Server::new(GreeterServer::new(Echo))
        .binary_logger(binlog)
        .intercept(|rpc: &mut pbrs_grpc::Rpc| {
            assert!(
                rpc.metadata()
                    .get_all_bin("grpc-trace-bin")
                    .next()
                    .is_none()
            );
            Ok(())
        });
    let _server = Guard {
        task: tokio::spawn(async move { server.serve_listener(listener).await.unwrap() }),
    };
    let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (mut client, connection) = h2::client::handshake(tcp).await.unwrap();
    let _driver = Guard {
        task: tokio::spawn(async move { connection.await.unwrap() }),
    };
    for ordinary_metadata in [false, true] {
        let mut request = http::Request::post(format!("http://{addr}/helloworld.Greeter/SayHello"))
            .header("content-type", "application/grpc")
            .header("te", "trailers")
            .header("grpc-trace-bin", "AQ==, !, Ag")
            .header("grpc-trace-bin", "AP8=")
            .header("grpc-other-bin", "Aw")
            .header("authorization", "private");
        if ordinary_metadata {
            request = request.header("x-extra", "abc");
        }
        let (response, mut send) = client
            .send_request(request.body(()).unwrap(), false)
            .unwrap();
        send.send_data(bytes::Bytes::from_static(&[0; 5]), true)
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let mut body = response.await.unwrap().into_body();
            while let Some(data) = body.data().await {
                data.unwrap();
            }
            assert_eq!(body.trailers().await.unwrap().unwrap()["grpc-status"], "0");
        })
        .await
        .unwrap();
        let records = sink.records();
        let entry = &records
            .iter()
            .rfind(|r| r.entry.event == EventType::ClientHeader)
            .unwrap()
            .entry;
        assert_eq!(entry.payload_truncated, ordinary_metadata);
        let metadata = header_payload(entry);
        let traces: Vec<_> = metadata
            .iter()
            .filter(|(k, _)| k == "grpc-trace-bin")
            .map(|(_, value)| value.as_slice())
            .collect();
        assert_eq!(traces, [&[1][..], &[2], &[0, 255]]);
        assert!(metadata.iter().all(|(k, _)| k == "grpc-trace-bin"));
    }
}

/// `HelloRequest`/`HelloReply` with a one-field string payload.
fn framed_string(value: &str) -> Vec<u8> {
    let mut out = vec![0x0A, value.len() as u8];
    out.extend_from_slice(value.as_bytes());
    out
}

const UNARY_EVENTS: [EventType; 6] = [
    EventType::ClientHeader,
    EventType::ClientMessage,
    EventType::ClientHalfClose,
    EventType::ServerHeader,
    EventType::ServerMessage,
    EventType::ServerTrailer,
];

#[tokio::test]
async fn unary_logs_full_sequence_both_sides() {
    let (client, client_sink, server_sink, _guard) = logged_pair("*").await;
    let reply = client
        .say_hello(Request::new(hello_request("world")))
        .await
        .expect("rpc")
        .into_inner();
    assert_eq!(reply.message().to_str().unwrap_or(""), "world");

    assert_client_peer(
        &client_sink.records(),
        EventType::ServerHeader,
        client.channel().authority().parse().expect("TCP address"),
    );
    let client_records = client_sink.records();
    let server_records = server_sink.records();
    assert_eq!(events_of(&client_records), UNARY_EVENTS);
    assert_eq!(events_of(&server_records), UNARY_EVENTS);
    assert_call_shape(&client_records, Logger::Client);
    assert_call_shape(&server_records, Logger::Server);

    // Request bytes are exact on both sides.
    assert_eq!(message_data(&client_records, 1), framed_string("world"));
    assert_eq!(message_data(&server_records, 1), framed_string("world"));
    // The echo reply is exact on both sides.
    assert_eq!(message_data(&client_records, 4), framed_string("world"));
    assert_eq!(message_data(&server_records, 4), framed_string("world"));

    // Server attaches the peer once, on the client header.
    let peer = server_records[0].entry.peer.as_ref().expect("peer");
    assert_eq!(peer.addr_type, AddressType::Ipv4);
    assert_eq!(peer.address, "127.0.0.1");
    assert_ne!(peer.ip_port, 0);
    for record in server_records.iter().skip(1) {
        assert_eq!(record.entry.peer, None);
    }

    // Client header carries routing fields.
    match client_records[0].entry.payload.as_ref().expect("payload") {
        Payload::ClientHeader(h) => {
            assert_eq!(h.method_name, "/helloworld.Greeter/SayHello");
            assert!(h.authority.starts_with("127.0.0.1:"), "{}", h.authority);
        }
        other => panic!("expected client header, got {other:?}"),
    }
    // Trailer carries the OK status on both sides.
    for records in [&client_records, &server_records] {
        match records[5].entry.payload.as_ref().expect("payload") {
            Payload::Trailer(t) => {
                assert_eq!(t.status_code, 0);
                assert_eq!(t.status_message, "");
            }
            other => panic!("expected trailer, got {other:?}"),
        }
    }

    // Every emitted byte string decodes under the real schema.
    for record in client_records.iter().chain(server_records.iter()) {
        let Some(text) = protoc_decode(&record.bytes) else {
            eprintln!("skipping protoc check: protoc unavailable");
            return;
        };
        assert!(text.contains("call_id:"), "no call_id in:\n{text}");
    }
}

#[tokio::test]
async fn server_streaming_logs_every_message() {
    let (client, client_sink, server_sink, _guard) = logged_pair("*").await;
    let mut stream = client
        .server_hello(Request::new(hello_request("a,b")))
        .await
        .expect("rpc")
        .into_inner();
    let mut seen = Vec::new();
    while let Some(msg) = stream.message().await.expect("message") {
        seen.push(msg.message().to_str().unwrap_or("").to_string());
    }
    assert_eq!(seen, vec!["a", "b"]);

    let expected = vec![
        EventType::ClientHeader,
        EventType::ClientMessage,
        EventType::ClientHalfClose,
        EventType::ServerHeader,
        EventType::ServerMessage,
        EventType::ServerMessage,
        EventType::ServerTrailer,
    ];
    assert_client_peer(
        &client_sink.records(),
        EventType::ServerHeader,
        client.channel().authority().parse().expect("TCP address"),
    );
    let client_records = client_sink.records();
    let server_records = server_sink.records();
    assert_eq!(events_of(&client_records), expected);
    assert_eq!(events_of(&server_records), expected);
    assert_call_shape(&client_records, Logger::Client);
    assert_call_shape(&server_records, Logger::Server);
    assert_eq!(message_data(&client_records, 1), framed_string("a,b"));
    assert_eq!(message_data(&client_records, 4), framed_string("a"));
    assert_eq!(message_data(&client_records, 5), framed_string("b"));
    assert_eq!(message_data(&server_records, 4), framed_string("a"));
    assert_eq!(message_data(&server_records, 5), framed_string("b"));
}

#[tokio::test]
async fn client_streaming_logs_every_message() {
    let (client, client_sink, server_sink, _guard) = logged_pair("*").await;
    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(hello_request("ada")).await.expect("send");
    tx.send(hello_request("bob")).await.expect("send");
    drop(tx);
    let reply = call.await.expect("rpc").into_inner();
    assert_eq!(reply.message().to_str().unwrap_or(""), "ada,bob");

    let expected = vec![
        EventType::ClientHeader,
        EventType::ClientMessage,
        EventType::ClientMessage,
        EventType::ClientHalfClose,
        EventType::ServerHeader,
        EventType::ServerMessage,
        EventType::ServerTrailer,
    ];
    assert_client_peer(
        &client_sink.records(),
        EventType::ServerHeader,
        client.channel().authority().parse().expect("TCP address"),
    );
    let client_records = client_sink.records();
    let server_records = server_sink.records();
    assert_eq!(events_of(&client_records), expected);
    assert_eq!(events_of(&server_records), expected);
    assert_call_shape(&client_records, Logger::Client);
    assert_call_shape(&server_records, Logger::Server);
    assert_eq!(message_data(&server_records, 1), framed_string("ada"));
    assert_eq!(message_data(&server_records, 2), framed_string("bob"));
    assert_eq!(message_data(&server_records, 5), framed_string("ada,bob"));
}

#[tokio::test]
async fn bidi_logs_both_directions() {
    let (client, client_sink, server_sink, _guard) = logged_pair("*").await;
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(hello_request("x")).await.expect("send");
    tx.send(hello_request("y")).await.expect("send");
    drop(tx);
    let mut stream = call.await.expect("rpc").into_inner();
    let mut seen = Vec::new();
    while let Some(msg) = stream.message().await.expect("message") {
        seen.push(msg.message().to_str().unwrap_or("").to_string());
    }
    assert_eq!(seen, vec!["x", "y"]);

    assert_client_peer(
        &client_sink.records(),
        EventType::ServerHeader,
        client.channel().authority().parse().expect("TCP address"),
    );
    // Interleavings vary; both directions log two messages each.
    for (records, role) in [
        (&client_sink.records(), Logger::Client),
        (&server_sink.records(), Logger::Server),
    ] {
        assert_call_shape(records, role);
        let kinds = events_of(records);
        assert_eq!(kinds[0], EventType::ClientHeader);
        assert_eq!(kinds[kinds.len() - 1], EventType::ServerTrailer);
        assert_eq!(
            kinds
                .iter()
                .filter(|e| **e == EventType::ClientMessage)
                .count(),
            2
        );
        assert_eq!(
            kinds
                .iter()
                .filter(|e| **e == EventType::ServerMessage)
                .count(),
            2
        );
        assert_eq!(
            kinds
                .iter()
                .filter(|e| **e == EventType::ClientHalfClose)
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn exclusion_skips_one_method() {
    let (client, client_sink, server_sink, _guard) =
        logged_pair("*,-helloworld.Greeter/SayHello").await;
    client
        .say_hello(Request::new(hello_request("quiet")))
        .await
        .expect("rpc");
    assert!(client_sink.records().is_empty());
    assert!(server_sink.records().is_empty());

    let mut stream = client
        .server_hello(Request::new(hello_request("loud")))
        .await
        .expect("rpc")
        .into_inner();
    while stream.message().await.expect("message").is_some() {}
    assert!(!client_sink.records().is_empty());
    assert!(!server_sink.records().is_empty());
}

/// A peer cancellation is a server status, not an app-requested cancellation.
/// The split variant waits for the client to log the initial response header
/// before sending trailers, so the two response forms cannot collapse together.
async fn check_peer_cancelled_log(split: bool, logging: bool) {
    use std::time::Duration;

    let sink = Arc::new(VecSink::new());
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let (release, mut released) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        let mut conn = h2::server::handshake(socket).await.expect("handshake");
        let (request, mut respond) = conn
            .accept()
            .await
            .expect("request")
            .expect("request headers");
        let mut body = request.into_body();
        loop {
            tokio::select! {
                chunk = body.data() => match chunk {
                    Some(Ok(_)) => {}
                    Some(Err(error)) => panic!("request body: {error}"),
                    None => break,
                },
                accepted = conn.accept() => panic!("unexpected second request: {accepted:?}"),
            }
        }
        let mut builder = http::Response::builder()
            .status(http::StatusCode::OK)
            .header(http::header::CONTENT_TYPE, "application/grpc")
            .header("grpc-trace-bin", "AAE=");
        if !split {
            builder = builder
                .header("grpc-status", "1")
                .header("grpc-message", "peer-cancelled");
        }
        let response = builder.body(()).expect("response");
        if split {
            let mut send = respond.send_response(response, false).expect("headers");
            tokio::select! {
                result = &mut released => result.expect("release trailers"),
                accepted = conn.accept() => panic!("unexpected second request: {accepted:?}"),
            }
            let mut trailers = http::HeaderMap::new();
            trailers.insert("grpc-status", http::HeaderValue::from_static("1"));
            trailers.insert("grpc-trace-bin", http::HeaderValue::from_static("AgM"));
            trailers.insert(
                "grpc-message",
                http::HeaderValue::from_static("peer-cancelled"),
            );
            send.send_trailers(trailers).expect("trailers");
        } else {
            respond
                .send_response(response, true)
                .expect("trailers-only");
        }
        while let Some(result) = conn.accept().await {
            result.expect("drive response");
        }
    });

    let channel = Channel::connect(addr).await.expect("connect");
    let channel = if logging {
        channel.binary_logger(logger)
    } else {
        channel
    };
    let client = GreeterClient::new(channel);
    let call = client.say_hello(Request::new(hello_request("peer")));
    let handle = call.handle();
    let rpc = tokio::spawn(call);
    if split {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if events_of(&sink.records()).contains(&EventType::ServerHeader) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("initial headers observed before trailers");
        release.send(()).expect("release peer");
    } else {
        drop(release);
    }
    let status = tokio::time::timeout(Duration::from_secs(5), rpc)
        .await
        .expect("RPC completed")
        .expect("join")
        .expect_err("peer rejected call");
    assert_eq!(status.code(), Code::Cancelled);
    assert_eq!(status.message(), "peer-cancelled");
    // A handle used after the winning result cannot change its provenance.
    handle.cancel();
    let records = sink.records();
    if logging {
        assert_client_peer(
            &records,
            if split {
                EventType::ServerHeader
            } else {
                EventType::ServerTrailer
            },
            addr,
        );
        let events = events_of(&records);
        assert!(
            !events.contains(&EventType::Cancel),
            "client log: {events:?}"
        );
        let trailers: Vec<_> = records
            .iter()
            .filter(|record| record.entry.event == EventType::ServerTrailer)
            .collect();
        assert_eq!(trailers.len(), 1, "client log: {events:?}");
        match trailers[0].entry.payload.as_ref() {
            Some(Payload::Trailer(trailer)) => {
                assert_eq!(trailer.status_code, 1);
                assert_eq!(trailer.status_message, "peer-cancelled");
                let expected_trace = if split { [2, 3] } else { [0, 1] };
                assert_eq!(
                    trailer.metadata,
                    [("grpc-trace-bin".to_owned(), expected_trace.to_vec())]
                );
            }
            other => panic!("expected server trailer, got {other:?}"),
        }
        if split {
            let head = records
                .iter()
                .find(|r| r.entry.event == EventType::ServerHeader)
                .unwrap();
            assert_eq!(
                header_payload(&head.entry),
                [("grpc-trace-bin".to_owned(), vec![0, 1])]
            );
        }
        assert!(status.metadata().get_bin("grpc-trace-bin").is_none());
        // Reusing received metadata on another call does not send its reserved trace.
        let (outgoing, call) = logging_call("*", Logger::Client);
        call.log_client_header(status.metadata(), "/demo.Echo/Ping", "example.com", None);
        assert!(header_payload(&outgoing.records()[0].entry).is_empty());
    } else {
        assert!(records.is_empty());
    }
    server.abort();
}

#[tokio::test]
async fn unary_peer_cancelled_response_does_not_log_cancel() {
    check_peer_cancelled_log(false, true).await;
    check_peer_cancelled_log(true, true).await;
    check_peer_cancelled_log(false, false).await;
}

#[tokio::test]
async fn unary_cancel_during_blocked_upload_logs_once() {
    check_blocked_upload_cancel(|client, request| client.say_hello(request)).await;
}

#[tokio::test]
async fn server_streaming_cancel_during_blocked_upload_logs_once() {
    check_blocked_upload_cancel(|client, request| client.server_hello(request)).await;
}

async fn check_blocked_upload_cancel<T: std::fmt::Debug + Send + 'static>(
    start: impl FnOnce(&GreeterClient, Request<HelloRequest>) -> pbrs_grpc::Call<T>,
) {
    use std::time::Duration;

    let sink = Arc::new(VecSink::new());
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let (accepted, accepted_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        let mut conn = h2::server::handshake(socket).await.expect("handshake");
        let (request, _respond) = conn.accept().await.expect("request").expect("headers");
        accepted.send(()).expect("report headers");
        let _body = request.into_body();
        while let Some(Ok(_)) = conn.accept().await {}
    });
    let channel = Channel::connect_with(
        addr,
        pbrs_grpc::ChannelConfig::new()
            .connections(1)
            .max_send_buffer_size(1024),
    )
    .await
    .expect("connect")
    .byte_budget(256 * 1024)
    .binary_logger(logger);
    let client = GreeterClient::new(channel);
    let mut request = Request::new(hello_request(&"x".repeat(128 * 1024)));
    request.set_timeout(Duration::from_secs(3));
    let call = start(&client, request);
    let handle = call.handle();
    let task = tokio::spawn(call);
    tokio::time::timeout(Duration::from_secs(2), accepted_rx)
        .await
        .expect("request headers reached peer")
        .expect("server accepted request");
    handle.cancel();
    let status = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("cancel interrupts upload")
        .expect("join")
        .expect_err("cancelled call");
    assert_eq!(status.code(), Code::Cancelled);
    handle.cancel();
    let events = events_of(&sink.records());
    assert!(!events.contains(&EventType::ServerTrailer), "{events:?}");
    assert_eq!(
        events
            .iter()
            .filter(|event| **event == EventType::Cancel)
            .count(),
        1,
        "client log: {events:?}"
    );
    server.abort();
}

static REUSED_LOCAL_CANCEL: std::sync::OnceLock<Status> = std::sync::OnceLock::new();
#[allow(
    clippy::disallowed_types,
    reason = "short test lock never crosses await"
)]
static CANCEL_DURING_DECODE: std::sync::Mutex<Option<pbrs_grpc::CallHandle>> =
    std::sync::Mutex::new(None);

#[derive(Debug)]
struct ReturnPreviousCancellation;

impl pbrs_grpc::codec::CodecMessage for ReturnPreviousCancellation {
    fn encoded_len(&self) -> usize {
        0
    }

    fn encode_payload<W: pbrs::WireOut>(&self, _out: &mut W) -> Result<(), Status> {
        Ok(())
    }

    fn decode_payload(_payload: bytes::Bytes) -> Result<Self, Status> {
        let handle = CANCEL_DURING_DECODE.lock().expect("handle lock").take();
        if let Some(handle) = handle {
            // Cancel races with the response while the codec is being polled.
            handle.cancel();
        }
        Err(REUSED_LOCAL_CANCEL.get().expect("previous status").clone())
    }

    fn empty() -> Self {
        Self
    }
}

#[tokio::test]
async fn unary_reused_status_and_cancel_during_decode_have_distinct_logs() {
    use std::time::Duration;

    let (started, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
    let blocker_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind blocker");
    let blocker_addr = blocker_listener.local_addr().expect("address");
    let blocker = tokio::spawn(async move {
        Server::new(GreeterServer::new(Blocker { started }))
            .serve_listener(blocker_listener)
            .await
            .ok();
    });
    let first_sink = Arc::new(VecSink::new());
    let first_logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), first_sink);
    let first = GreeterClient::new(
        Channel::connect(blocker_addr)
            .await
            .expect("connect blocker")
            .binary_logger(first_logger),
    );
    let call = first.say_hello(Request::new(hello_request("blocked")));
    let handle = call.handle();
    let task = tokio::spawn(call);
    tokio::time::timeout(Duration::from_secs(5), started_rx.recv())
        .await
        .expect("handler starts")
        .expect("handler signal");
    handle.cancel();
    let previous = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("first call completes")
        .expect("join")
        .expect_err("first call is cancelled");
    assert_eq!(previous.code(), Code::Cancelled);
    REUSED_LOCAL_CANCEL
        .set(previous)
        .expect("set previous status");
    blocker.abort();

    let echo_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind echo");
    let echo_addr = echo_listener.local_addr().expect("address");
    let echo = tokio::spawn(async move {
        Server::new(GreeterServer::new(Echo))
            .serve_listener(echo_listener)
            .await
            .ok();
    });
    for cancel_during_decode in [false, true] {
        let sink = Arc::new(VecSink::new());
        let logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
        let channel = Channel::connect(echo_addr)
            .await
            .expect("connect echo")
            .binary_logger(logger);
        let call = channel.unary::<HelloRequest, ReturnPreviousCancellation>(
            "/helloworld.Greeter/SayHello",
            Request::new(hello_request("echo")),
        );
        if cancel_during_decode {
            *CANCEL_DURING_DECODE.lock().expect("handle lock") = Some(call.handle());
        }
        let status = tokio::time::timeout(Duration::from_secs(5), call)
            .await
            .expect("second call completes")
            .expect_err("codec returns previous status");
        assert_eq!(status.code(), Code::Cancelled);
        let events = events_of(&sink.records());
        assert_eq!(
            events
                .iter()
                .filter(|event| **event == EventType::Cancel)
                .count(),
            usize::from(cancel_during_decode),
            "only an actual cancel request is logged: {events:?}"
        );
        if cancel_during_decode {
            let header = events
                .iter()
                .position(|event| *event == EventType::ClientHeader)
                .expect("header event");
            let cancel = events
                .iter()
                .position(|event| *event == EventType::Cancel)
                .expect("cancel event");
            assert!(header < cancel, "header precedes cancel: {events:?}");
        }
    }
    echo.abort();
}

#[tokio::test]
async fn unary_cancel_before_poll_logs_no_header_after_cancel() {
    let (client, sink, _server_sink, _guard) = logged_pair("*").await;
    let call = client.say_hello(Request::new(hello_request("cancelled")));
    call.cancel();
    let status = call.await.expect_err("cancelled before poll");
    assert_eq!(status.code(), Code::Cancelled);
    assert_eq!(events_of(&sink.records()), [EventType::Cancel]);
}

/// A sink can request cancellation while receiving a header. Its callback
/// must run outside the cancellation registry lock.
#[allow(
    clippy::disallowed_types,
    reason = "short test lock never crosses await"
)]
#[derive(Debug)]
struct CancelOnHeader {
    sink: VecSink,
    handle: std::sync::Mutex<Option<pbrs_grpc::CallHandle>>,
}

impl Sink for CancelOnHeader {
    fn emit(&self, record: &LogRecord) {
        self.sink.emit(record);
        if record.entry.event == EventType::ClientHeader {
            let handle = self.handle.lock().expect("handle lock").take();
            if let Some(handle) = handle {
                handle.cancel();
            }
        }
    }
}

#[allow(
    clippy::disallowed_types,
    reason = "short test lock never crosses await"
)]
#[tokio::test]
async fn unary_cancel_from_header_sink_follows_header() {
    use std::time::Duration;

    let sink = Arc::new(CancelOnHeader {
        sink: VecSink::new(),
        handle: std::sync::Mutex::new(None),
    });
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let server = tokio::spawn(async move {
        Server::new(GreeterServer::new(Echo))
            .serve_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(
        Channel::connect(addr)
            .await
            .expect("connect")
            .binary_logger(logger),
    );
    let call = client.say_hello(Request::new(hello_request("cancel")));
    *sink.handle.lock().expect("handle lock") = Some(call.handle());
    let status = tokio::time::timeout(Duration::from_secs(5), call)
        .await
        .expect("callback did not deadlock")
        .expect_err("callback cancelled");
    assert_eq!(status.code(), Code::Cancelled);
    assert_eq!(
        events_of(&sink.sink.records()),
        [EventType::ClientHeader, EventType::Cancel]
    );
    server.abort();
}

#[tokio::test]
async fn unary_dropped_call_logs_one_cancel() {
    use std::time::Duration;

    let sink = Arc::new(VecSink::new());
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
    let (started, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let server = tokio::spawn(async move {
        Server::new(GreeterServer::new(Blocker { started }))
            .serve_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(
        Channel::connect(addr)
            .await
            .expect("connect")
            .binary_logger(logger),
    );
    let task = tokio::spawn(client.say_hello(Request::new(hello_request("blocked"))));
    tokio::time::timeout(Duration::from_secs(5), started_rx.recv())
        .await
        .expect("handler starts")
        .expect("handler signal");
    task.abort();
    let joined = task.await.expect_err("task aborted");
    assert!(joined.is_cancelled());
    let events = events_of(&sink.records());
    assert_eq!(
        events
            .iter()
            .filter(|event| **event == EventType::Cancel)
            .count(),
        1,
        "dropping the active call logs one cancel: {events:?}"
    );
    server.abort();
}

#[tokio::test]
async fn unpolled_unary_drop_has_no_binary_log() {
    let (client, sink, _server_sink, _guard) = logged_pair("*").await;
    let call = client.say_hello(Request::new(hello_request("never-polled")));
    drop(call);
    assert!(
        sink.is_empty(),
        "a never-polled call does not install a logger"
    );
    let next = client.say_hello(Request::new(hello_request("next")));
    next.cancel();
    assert_eq!(next.await.expect_err("cancelled").code(), Code::Cancelled);
    let records = sink.records();
    assert_eq!(events_of(&records), [EventType::Cancel]);
    assert_eq!(
        records[0].entry.call_id, 1,
        "unpolled calls must not consume call ids"
    );
}

#[tokio::test]
async fn unary_local_rejection_precedes_cancel_logger_registration() {
    let sink = Arc::new(VecSink::new());
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let server = tokio::spawn(async move {
        Server::new(GreeterServer::new(Echo))
            .serve_listener(listener)
            .await
            .ok();
    });
    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .binary_logger(logger)
        .intercept(|_: &mut pbrs_grpc::Outgoing<'_>| {
            Err(Status::unauthenticated("local rejection"))
        });
    let call = channel.unary::<HelloRequest, HelloReply>(
        "/helloworld.Greeter/SayHello",
        Request::new(hello_request("rejected")),
    );
    call.cancel();
    let status = call.await.expect_err("local rejection wins");
    assert_eq!(status.code(), Code::Unauthenticated);
    assert!(
        sink.is_empty(),
        "early rejection precedes logger registration"
    );
    server.abort();
}

#[tokio::test]
async fn filtered_unary_cancellation_has_no_binary_log() {
    let (client, sink, _server_sink, _guard) = logged_pair("*,-helloworld.Greeter/SayHello").await;
    let call = client.say_hello(Request::new(hello_request("filtered")));
    call.cancel();
    let status = call.await.expect_err("cancelled");
    assert_eq!(status.code(), Code::Cancelled);
    assert!(sink.is_empty(), "excluded method must not emit records");
}

/// Blocks unary handlers until the test releases them, signalling entry.
struct Blocker {
    started: tokio::sync::mpsc::UnboundedSender<()>,
}

impl Greeter for Blocker {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        self.started.send(()).ok();
        std::future::pending().await
    }
}

#[tokio::test]
async fn cancel_logs_both_sides() {
    let client_sink = Arc::new(VecSink::new());
    let server_sink = Arc::new(VecSink::new());
    let client_log = BinaryLogger::new(
        BinaryLogFilter::parse("*").expect("filter"),
        client_sink.clone(),
    );
    let server_log = BinaryLogger::new(
        BinaryLogFilter::parse("*").expect("filter"),
        server_sink.clone(),
    );
    let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
    let listener = tokio::net::TcpListener::bind(std::net::SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let task = tokio::spawn(async move {
        Server::new(GreeterServer::new(Blocker {
            started: started_tx,
        }))
        .binary_logger(server_log)
        .serve_listener(listener)
        .await
        .ok();
    });
    let _guard = Guard { task };
    let channel = Channel::connect(addr).await.expect("connect");
    let client = GreeterClient::new(channel.binary_logger(client_log));

    let call = client.say_hello(Request::new(hello_request("never")));
    let handle = call.handle();
    let rpc = tokio::spawn(call);
    started_rx.recv().await.expect("handler started");
    handle.cancel();
    let outcome = rpc.await.expect("join");
    assert_eq!(outcome.expect_err("cancelled").code(), Code::Cancelled);

    let client_kinds = events_of(&client_sink.records());
    assert_eq!(
        client_kinds
            .iter()
            .filter(|event| **event == EventType::Cancel)
            .count(),
        1,
        "client log: {client_kinds:?}"
    );
    // The server notices the reset asynchronously; wait for it.
    let mut server_kinds = Vec::new();
    for _ in 0..200 {
        server_kinds = events_of(&server_sink.records());
        if server_kinds.contains(&EventType::Cancel) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(
        server_kinds.contains(&EventType::Cancel),
        "server log: {server_kinds:?}"
    );
}

#[tokio::test]
async fn caps_apply_end_to_end() {
    let (client, client_sink, server_sink, _guard) = logged_pair("*{h:4;m:2}").await;
    let mut req = Request::new(hello_request("world"));
    req.metadata_mut()
        .insert("x-long", "abcdef")
        .expect("insert");
    req.metadata_mut().insert("x", "123").unwrap();
    client.say_hello(req).await.expect("rpc");

    for records in [client_sink.records(), server_sink.records()] {
        assert_eq!(events_of(&records), UNARY_EVENTS);
        // Message payloads truncated to 2 bytes, full length kept.
        for index in [1, 4] {
            let record = &records[index];
            assert!(record.entry.payload_truncated, "message {index}");
            match record.entry.payload.as_ref().expect("payload") {
                Payload::Message(m) => {
                    assert_eq!(m.length, 7);
                    assert_eq!(m.data.len(), 2);
                }
                other => panic!("expected message, got {other:?}"),
            }
        }
        assert_eq!(
            header_payload(&records[0].entry),
            [("x".to_owned(), b"123".to_vec())]
        );
        assert!(records[0].entry.payload_truncated);
    }
}

#[derive(Clone, Copy)]
enum UploadShape {
    Unary,
    ServerStreaming,
    ClientStreamingClosed,
    ClientStreamingLive,
    BidiLive,
}

async fn assert_early_upload_rejection_logs_trailer(shape: UploadShape, code: Code) {
    use std::time::Duration;

    let sink = Arc::new(VecSink::new());
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);

    // Shrink the server H2 stream window to 64 bytes so a 4 KiB request upload
    // stalls while the server returns a trailers-only rejection.
    let server = tokio::spawn(async move {
        let mut builder = h2::server::Builder::new();
        builder.initial_window_size(64);
        let mut conn = builder
            .handshake::<_, bytes::Bytes>(server_io)
            .await
            .expect("handshake");
        let (_req, mut respond) = conn
            .accept()
            .await
            .expect("request")
            .expect("request headers");
        let response = http::Response::builder()
            .status(http::StatusCode::OK)
            .header(http::header::CONTENT_TYPE, "application/grpc")
            .header("grpc-status", code.to_i32().to_string())
            .header("grpc-message", "early-rejection")
            .header("x-reject", "early")
            .body(())
            .expect("response");
        respond
            .send_response(response, true)
            .expect("trailers-only rejection");
        while let Some(result) = conn.accept().await {
            let _ = result;
        }
    });

    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("channel")
        .binary_logger(logger);
    let client = GreeterClient::new(channel);
    let big = "x".repeat(4096);

    let status = tokio::time::timeout(Duration::from_secs(5), async {
        match shape {
            UploadShape::Unary => client
                .say_hello(Request::new(hello_request(&big)))
                .await
                .expect_err("unary rejected"),
            UploadShape::ServerStreaming => client
                .server_hello(Request::new(hello_request(&big)))
                .await
                .expect_err("server streaming rejected"),
            UploadShape::ClientStreamingClosed => {
                let (tx, call) = client.client_hello(Request::new(()));
                tx.send(hello_request(&big)).await.expect("queue message");
                drop(tx);
                call.await.expect_err("closed client streaming rejected")
            }
            UploadShape::ClientStreamingLive => {
                let (tx, call) = client.client_hello(Request::new(()));
                let uploader = tokio::spawn(async move {
                    let _ = tx.send(hello_request(&big)).await;
                });
                let err = call.await.expect_err("live client streaming rejected");
                let _ = uploader.await;
                err
            }
            UploadShape::BidiLive => {
                let (tx, call) = client.stream_hello(Request::new(()));
                let uploader = tokio::spawn(async move {
                    let _ = tx.send(hello_request(&big)).await;
                });
                let err = match call.await {
                    Err(err) => err,
                    Ok(resp) => resp
                        .into_inner()
                        .message()
                        .await
                        .expect_err("bidi stream rejected"),
                };
                let _ = uploader.await;
                err
            }
        }
    })
    .await
    .expect("RPC completed");

    assert_eq!(status.code(), code);
    assert_eq!(status.message(), "early-rejection");

    let records = sink.records();
    let events = events_of(&records);
    assert!(
        !events.contains(&EventType::Cancel),
        "early peer rejection must not log Cancel: {events:?}"
    );
    let trailers: Vec<_> = records
        .iter()
        .filter(|r| r.entry.event == EventType::ServerTrailer)
        .collect();
    assert_eq!(
        trailers.len(),
        1,
        "expected exactly one ServerTrailer for early rejection: {events:?}"
    );
    match trailers[0].entry.payload.as_ref().expect("trailer payload") {
        Payload::Trailer(t) => {
            assert_eq!(t.status_code, code as u32);
            assert_eq!(t.status_message, "early-rejection");
            let x_reject = t
                .metadata
                .iter()
                .find(|(k, _)| k == "x-reject")
                .map(|(_, v)| v.as_slice());
            assert_eq!(x_reject, Some(&b"early"[..]));
        }
        other => panic!("expected trailer payload, got {other:?}"),
    }
    server.abort();
}

#[tokio::test]
async fn early_upload_rejection_logs_server_trailer_across_unary_and_streaming() {
    for shape in [
        UploadShape::Unary,
        UploadShape::ServerStreaming,
        UploadShape::ClientStreamingClosed,
        UploadShape::ClientStreamingLive,
        UploadShape::BidiLive,
    ] {
        for code in [
            Code::PermissionDenied,
            Code::DeadlineExceeded,
            Code::Cancelled,
        ] {
            assert_early_upload_rejection_logs_trailer(shape, code).await;
        }
    }
}

#[tokio::test]
async fn streaming_cancel_and_peer_cancelled_distinguish_provenance_in_binlog() {
    use std::time::Duration;

    // 1. Mid-stream drop of Streaming<T> emits exactly one Cancel on the client.
    {
        let (client, client_sink, _server_sink, _guard) = logged_pair("*").await;
        let mut stream = client
            .server_hello(Request::new(hello_request("one,two,three")))
            .await
            .expect("headers")
            .into_inner();
        let first = stream
            .message()
            .await
            .expect("first ok")
            .expect("first item");
        assert_eq!(first.message().to_str().unwrap_or(""), "one");
        drop(stream);

        let events = events_of(&client_sink.records());
        assert_eq!(
            events.iter().filter(|e| **e == EventType::Cancel).count(),
            1,
            "dropping unfinished Streaming<T> logs one Cancel: {events:?}"
        );
    }

    // 2. Bidi tx.fail(Status::cancelled()) + handle.cancel() + drop(stream)
    //    deduplicates to a single Cancel event.
    {
        let (client, client_sink, _server_sink, _guard) = logged_pair("*").await;
        let (tx, call) = client.stream_hello(Request::new(()));
        let handle = call.handle();
        tx.send(hello_request("one")).await.expect("send");
        let mut stream = call.await.expect("headers").into_inner();
        let _ = stream.message().await.expect("echo ok");
        tx.fail(Status::cancelled()).await;
        handle.cancel();
        drop(stream);

        let events = events_of(&client_sink.records());
        assert_eq!(
            events.iter().filter(|e| **e == EventType::Cancel).count(),
            1,
            "StreamSender::fail + CallHandle::cancel + drop deduplicate to one Cancel: {events:?}"
        );
    }

    // 3. Peer returning grpc-status = 1 (CANCELLED) on a server-streaming call
    //    logs ServerTrailer(status_code = 1) and zero Cancel events, even if
    //    CallHandle::cancel() is invoked after completion.
    {
        let sink = Arc::new(VecSink::new());
        let logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
        let (client_io, server_io) = tokio::io::duplex(64 * 1024);

        let server = tokio::spawn(async move {
            let mut conn = h2::server::handshake(server_io).await.expect("handshake");
            let (req, mut respond) = conn
                .accept()
                .await
                .expect("request")
                .expect("request headers");
            let mut body = req.into_body();
            while let Some(chunk) = body.data().await {
                let _ = chunk.expect("body");
            }
            let head = http::Response::builder()
                .status(http::StatusCode::OK)
                .header(http::header::CONTENT_TYPE, "application/grpc")
                .body(())
                .expect("head");
            let mut send = respond.send_response(head, false).expect("send head");
            let mut trailers = http::HeaderMap::new();
            trailers.insert("grpc-status", http::HeaderValue::from_static("1"));
            trailers.insert(
                "grpc-message",
                http::HeaderValue::from_static("peer-stream-cancelled"),
            );
            send.send_trailers(trailers).expect("send trailers");
            while let Some(result) = conn.accept().await {
                let _ = result;
            }
        });

        let channel = Channel::from_io(client_io, "localhost")
            .await
            .expect("channel")
            .binary_logger(logger);
        let client = GreeterClient::new(channel);
        let call = client.server_hello(Request::new(hello_request("peer")));
        let handle = call.handle();
        let mut stream = tokio::time::timeout(Duration::from_secs(5), call)
            .await
            .expect("headers timeout")
            .expect("headers")
            .into_inner();
        let status = tokio::time::timeout(Duration::from_secs(5), stream.message())
            .await
            .expect("trailers timeout")
            .expect_err("peer cancelled stream");
        assert_eq!(status.code(), Code::Cancelled);
        assert_eq!(status.message(), "peer-stream-cancelled");
        handle.cancel();
        drop(stream);

        let records = sink.records();
        let events = events_of(&records);
        assert!(
            !events.contains(&EventType::Cancel),
            "peer CANCELLED on stream must not log Cancel: {events:?}"
        );
        let trailers: Vec<_> = records
            .iter()
            .filter(|r| r.entry.event == EventType::ServerTrailer)
            .collect();
        assert_eq!(trailers.len(), 1, "events: {events:?}");
        match trailers[0].entry.payload.as_ref().expect("trailer") {
            Payload::Trailer(t) => assert_eq!(t.status_code, 1),
            other => panic!("expected trailer, got {other:?}"),
        }
        server.abort();
    }
}

// Both encodings are valid HelloRequest and HelloReply payloads. The second uses a detached
// Bytes field between two copied parts of the same protobuf string.
struct SplitName(bool);
impl pbrs_grpc::CodecMessage for SplitName {
    fn encoded_len(&self) -> usize {
        if self.0 { 7 } else { 5 }
    }
    fn encode_payload<W: pbrs::WireOut>(&self, out: &mut W) -> Result<(), Status> {
        if self.0 {
            out.put_slice(b"\x0a\x05");
            out.put_shared(&bytes::Bytes::from_static(b"ab"));
            out.put_slice(b"cde");
        } else {
            out.put_slice(b"\x0a\x03one");
        }
        Ok(())
    }
    fn decode_payload(_: bytes::Bytes) -> Result<Self, Status> {
        Err(Status::unimplemented("outbound fixture"))
    }
    fn empty() -> Self {
        Self(false)
    }
}

const MESSAGE_CAPS: [(&str, usize); 3] = [("*", usize::MAX), ("*{m:5}", 5), ("*{m:0}", 0)];

fn assert_message_logs(sinks: [&VecSink; 2], event: EventType, messages: &[&[u8]], cap: usize) {
    let expected: Vec<_> = messages
        .iter()
        .map(|msg| {
            (
                msg.len() as u32,
                msg[..cap.min(msg.len())].to_vec(),
                msg.len() > cap,
            )
        })
        .collect();
    for sink in sinks {
        let actual: Vec<_> = sink
            .records()
            .into_iter()
            .filter(|record| record.entry.event == event)
            .map(|record| match record.entry.payload {
                Some(Payload::Message(msg)) => {
                    (msg.length, msg.data, record.entry.payload_truncated)
                }
                payload => panic!("unexpected message {payload:?}"),
            })
            .collect();
        assert_eq!(actual, expected, "{event:?}, cap {cap}");
    }
}

#[tokio::test]
async fn closed_upload_logs_one_complete_message_across_shared_segments() {
    for (filter, cap) in MESSAGE_CAPS {
        let (client, client_sink, server_sink, _guard) = logged_pair(filter).await;
        let (tx, call) = client.channel().client_streaming::<SplitName, HelloReply>(
            "/helloworld.Greeter/ClientHello",
            Request::new(()),
        );
        tx.send(SplitName(false)).await.unwrap();
        tx.send(SplitName(true)).await.unwrap();
        tx.close();
        assert_eq!(
            call.await.unwrap().get_ref().message().to_str().unwrap(),
            "one,abcde"
        );

        assert_message_logs(
            [&server_sink, &client_sink],
            EventType::ClientMessage,
            &[b"\x0a\x03one", b"\x0a\x05abcde"],
            cap,
        );
    }
}

#[tokio::test]
async fn unary_logs_one_complete_message_across_shared_segments_in_both_directions() {
    struct SplitReply;
    impl pbrs_grpc::Service for SplitReply {
        const NAME: &'static str = "test.SplitReply";

        async fn call(&self, rpc: pbrs_grpc::Rpc) {
            rpc.unary(|request: Request<HelloRequest>| async move {
                assert_eq!(request.get_ref().name().to_str().unwrap(), "abcde");
                Ok(Response::new(SplitName(true)))
            })
            .await;
        }
    }

    for (filter, cap) in MESSAGE_CAPS {
        let client_sink = Arc::new(VecSink::new());
        let server_sink = Arc::new(VecSink::new());
        let logger = |sink: &Arc<VecSink>| {
            BinaryLogger::new(BinaryLogFilter::parse(filter).unwrap(), sink.clone())
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = Server::new(SplitReply).binary_logger(logger(&server_sink));
        let _guard = Guard {
            task: tokio::spawn(async move {
                server.serve_listener(listener).await.unwrap();
            }),
        };
        let channel = Channel::connect(address)
            .await
            .unwrap()
            .binary_logger(logger(&client_sink));
        let response = channel
            .unary::<SplitName, HelloReply>("/test.SplitReply/Echo", Request::new(SplitName(true)))
            .await
            .unwrap();
        assert_eq!(response.get_ref().message().to_str().unwrap(), "abcde");
        for event in [EventType::ClientMessage, EventType::ServerMessage] {
            assert_message_logs(
                [&client_sink, &server_sink],
                event,
                &[b"\x0a\x05abcde"],
                cap,
            );
        }
    }
}
