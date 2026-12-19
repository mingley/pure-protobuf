const CLIENT: &str = concat!(
    include_str!("../../src/client.rs"),
    include_str!("../../src/client/channel.rs"),
    include_str!("../../src/client/call.rs"),
    include_str!("../../src/client/config_glue.rs"),
    include_str!("../../src/client/pool.rs"),
    include_str!("../../src/client/retry.rs"),
    include_str!("../../src/client/streaming.rs"),
    include_str!("../../src/client/unary.rs"),
);

fn check_links(source: &str, apis: &[&str]) {
    let docs = source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            line.strip_prefix("///")
                .or_else(|| line.strip_prefix("//!"))
        })
        .collect::<String>();
    for api in apis {
        assert!(
            docs.contains(&format!("[`{api}`]")),
            "missing API link: {api}"
        );
    }
}

#[test]
fn channel_call_apis_document_hand_written_services() {
    check_links(
        CLIENT,
        &[
            "crate::Service",
            "Self::from_io",
            "Self::max_encoding_message_size",
            "Self::max_decoding_message_size",
            "Code::ResourceExhausted",
        ],
    );
}

#[test]
fn official_interop_rustdoc_names_every_transport() {
    check_links(
        include_str!("../../src/testing.rs"),
        &[
            "TestServiceClient",
            "TestServiceServer",
            "InteropTestService",
            "crate::Outgoing",
            "crate::ResponseParts",
            "crate::Status",
        ],
    );
}

#[test]
fn config_links_to_service_config() {
    check_links(
        include_str!("../../src/config.rs"),
        &["crate::Channel", "crate::ServiceConfig"],
    );
}

#[test]
fn config_links_to_connection_lifetimes() {
    check_links(
        include_str!("../../src/config.rs"),
        &[
            "Self::max_connection_age",
            "ServerConfig::max_connection_idle",
        ],
    );
}

#[test]
fn client_interceptor_links_to_both_directions() {
    check_links(
        include_str!("../../src/interceptor.rs"),
        &[
            "crate::Channel::intercept",
            "Interceptor",
            "ResponseInterceptor",
        ],
    );
}

#[test]
fn tls_links_to_trust_configuration() {
    check_links(
        include_str!("../../src/tls.rs"),
        &["Self::webpki", "Self::from_rustls"],
    );
}

#[test]
fn config_links_to_timeout_and_capacity_controls() {
    check_links(
        include_str!("../../src/config.rs"),
        &[
            "crate::Channel",
            "crate::ServiceConfig",
            "Self::tcp_keepalive",
            "Self::keep_alive_interval",
            "Self::max_concurrent_rpcs",
        ],
    );
}

#[test]
fn server_links_to_drain_and_flow_control() {
    check_links(
        concat!(
            include_str!("../../src/server.rs"),
            include_str!("../../src/server/accept.rs"),
            include_str!("../../src/server/builder.rs"),
            include_str!("../../src/server/connection.rs"),
            include_str!("../../src/server/dispatch.rs"),
            include_str!("../../src/server/drain.rs"),
            include_str!("../../src/server/router.rs"),
            include_str!("../../src/server/rpc.rs"),
        ),
        &[
            "Self::max_send_buffer_size",
            "Self::max_concurrent_rpcs",
            "Self::serve_with_shutdown",
        ],
    );
}

#[test]
fn request_and_response_document_deadlines_and_local_state() {
    check_links(
        concat!(
            include_str!("../../src/request.rs"),
            include_str!("../../src/request/response.rs"),
        ),
        &[
            "crate::Channel::send_compressed",
            "crate::Server::send_compressed",
            "crate::ResponseInterceptor",
            "crate::Channel::on_response",
            "Self::metadata",
        ],
    );
}
