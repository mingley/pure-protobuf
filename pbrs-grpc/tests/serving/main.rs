//! Public gRPC serving contracts over TCP, TLS, mTLS, Unix sockets and caller-supplied I/O.
//!
//! Run a group with `cargo test -p pbrs-grpc --test serving -- drain::`.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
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
    // Deferred `start` futures intentionally wrap sync spawners in async
    // blocks: unwrapping would spawn eagerly and break test ordering.
    clippy::async_yields_async,
    unreachable_pub,
    reason = "integration tests"
)]

#[path = "../common/mod.rs"]
mod common;

use common::{
    Echo, name_of, name_of_request, req, reserve_loopback, serve_at, serve_on, spawn_greeter,
    until_ok,
};
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::telemetry::DiagnosticConfig;
use pbrs_grpc::{
    Call, Channel, ChannelConfig, ClientTls, Code, Codec, ConnectionInfo, Empty, FusedStream,
    Identity, Incoming, InteropTestService, MessageLimits, Outgoing, Payload, PeerCred,
    PeerIdentity, Request, Response, ResponseParameters, ResponseParts, Router, Rpc, Server,
    ServerConfig, ServerTls, Service, ServiceExt, SimpleRequest, SimpleResponse, Status, Streaming,
    StreamingInputCallRequest, StreamingInputCallResponse, StreamingOutputCallRequest,
    StreamingOutputCallResponse, TestService, TestServiceClient, TestServiceServer,
};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

// Shared test fixtures.
mod assertions;
mod connections;
mod handlers;
mod launch;
mod producers;
use assertions::*;
use connections::*;
use handlers::*;
use launch::*;
use producers::*;

mod authority;
mod call_cancellation;
mod client_deadlines;
mod client_limits;
mod client_metadata;
mod client_setup;
mod codecs;
mod compression;
mod concurrency;
mod configuration;
mod connect;
mod deadlines;
mod drain;
mod extensions;
mod frame_settings;
mod handler_cancellation;
mod handshake;
mod headers;
mod incoming;
mod interop;
mod lifetimes;
mod limits;
mod middleware;
mod mounted_settings;
mod overrides;
mod pool;
mod request_compression;
mod request_context;
mod reset_limits;
mod response_hooks;
mod reverser;
mod routing;
mod rustdoc;
mod send_buffer;
mod server_limits;
mod server_metadata;
mod sockets;
mod spawned_tasks;
mod status;
mod stream_cancellation;
mod streaming_tasks;
mod test_service;
mod trailers;
mod upload_failures;
mod user_agent;
mod wait_for_ready;
mod wait_timeouts;
mod windows;
