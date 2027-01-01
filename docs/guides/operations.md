# Operate a gRPC service

Add health checks, structured errors, metrics and traces to a running service,
replace its certificates and test it in memory. Each section stands alone.
Start with health, then add what your deployment needs.

**On this page**

- [Report health](#report-health)
- [Let tools discover your services](#let-tools-discover-your-services)
- [Return structured errors](#return-structured-errors)
- [Record metrics](#record-metrics)
- [Trace calls](#trace-calls)
- [Log requests safely](#log-requests-safely)
- [Replace a certificate](#replace-a-certificate)
- [Diagnose a failed call](#diagnose-a-failed-call)
- [Test a service in memory](#test-a-service-in-memory)

The recipes use the generated types and `MyGreeter` from the
[greeter example](../../examples/greeter/src/lib.rs). They need no optional
feature unless the section names one. The in-memory test also needs Tokio's
`io-util` feature.

<a id="health-checks"></a>
<a id="1-health-checking-grpchealthv1"></a>
<a id="mounting-the-health-service"></a>

## Report health

Mount the standard `grpc.health.v1` service so that load balancers and
orchestrators can tell whether to send traffic.

```rust recipe=health
use pbrs_grpc::health;
use pbrs_grpc::Router;
use pbrs_grpc_example_greeter::{GreeterServer, MyGreeter};

pub fn health_router() -> (Router, health::HealthReporter) {
    let (health_service, health_reporter) = health::service();
    health_reporter.set_serving("");
    health_reporter.set_serving(GreeterServer::<MyGreeter>::NAME);
    let router = Router::new()
        .add_service(GreeterServer::new(MyGreeter))
        .add_service(health_service);
    (router, health_reporter)
}
```

Keep the reporter. You need it to change the status later. The empty name
stands for the whole process.

<a id="dynamic-status-updates"></a>

### Change the status

```rust recipe=readiness
use pbrs_grpc::health::HealthReporter;
use pbrs_grpc_example_greeter::{GreeterServer, MyGreeter};

pub fn mark_not_ready(health_reporter: &HealthReporter) {
    health_reporter.set_not_serving(GreeterServer::<MyGreeter>::NAME);
    // Mark the entire process not serving during graceful drain.
    health_reporter.shutdown();
}
```

`shutdown()` marks every known name as not serving. To take a single service
out, use `set_not_serving` alone. `resume()` turns every name back on.

Clients can ask once with `Check` or subscribe with `Watch`. `List` returns
every registered name.

Not serving is only a signal. The server keeps accepting calls until you
[shut it down](production-service.md#graceful-shutdown).

<a id="reflection"></a>
<a id="2-server-reflection-grpcreflectionv1"></a>

## Let tools discover your services

Server reflection lets tools such as `grpcurl` and Postman call your service
without its `.proto` files.

```rust recipe=reflection
use pbrs_grpc::{reflection, Router, Status};
use pbrs_grpc_example_greeter::{FILE_DESCRIPTOR_SET, GreeterServer, MyGreeter};

pub fn reflection_router() -> Result<Router, Status> {
    // FILE_DESCRIPTOR_SET is emitted alongside the generated service code.
    let reflection_service = reflection::service([FILE_DESCRIPTOR_SET])?;
    Ok(Router::new()
        .add_service(GreeterServer::new(MyGreeter))
        .add_service(reflection_service))
}
```

<a id="inspecting-with-grpcurl"></a>

Then explore the service:

```bash
# List services
grpcurl -plaintext 127.0.0.1:50051 list

# Describe one service
grpcurl -plaintext 127.0.0.1:50051 describe hello.Greeter

# Make a call
grpcurl -plaintext -d '{"name": "Ada"}' 127.0.0.1:50051 hello.Greeter/SayHello
```

Older tools ask for `grpc.reflection.v1alpha`. Mount
`reflection::v1alpha_service` as well to support them.

Reflection shows your whole schema to anyone who can call it. Leave it off
public listeners, or restrict it with an
[authorization policy](interceptors.md#authorize-calls-with-a-policy).

<a id="status-codes"></a>
<a id="4-status-codes-and-rich-error-details"></a>
<a id="standard-status-codes"></a>

## Return structured errors

Return a `Status` with the code that fits the problem:

```rust
use pbrs_grpc::Status;

fn find(id: u64) -> Result<String, Status> {
    if id == 0 {
        return Err(Status::invalid_argument("id must be positive"));
    }
    Err(Status::not_found("no such record"))
}
```

There is a constructor for each code, such as `permission_denied`,
`resource_exhausted`, `internal` and `unavailable`. Clients can read the
message, so keep secrets out of it.

<a id="rich-errors-with-errordetails"></a>

### Add details a program can read

`ErrorDetails` attaches typed information, such as which field was wrong or
when to try again.

```rust recipe=rich_error
use pbrs_grpc::pb::{BadRequest, ErrorDetails, ErrorInfo, RetryInfo};
use pbrs_grpc::{Code, Status};
use std::time::Duration;

pub fn quota_status() -> Result<Status, Status> {
    let details = ErrorDetails::new()
        .with_error_info(ErrorInfo::with_reason("RATE_LIMITED", "api.example.com"))
        .with_retry_info(RetryInfo::with_retry_delay(Duration::from_secs(5)))
        .with_bad_request(BadRequest::with_field("user_id", "must be positive"));
    Status::from_error_details(Code::ResourceExhausted, "quota exceeded", &details)
}
```

Read the details on the client:

```rust recipe=inspect_error
pub fn invalid_fields(status: &pbrs_grpc::Status) -> Vec<String> {
    status.bad_request().map_or_else(Vec::new, |bad_request| {
        bad_request.field_violations().iter()
            .map(|violation| violation.field().to_str().unwrap_or_default().to_owned())
            .collect()
    })
}
```

The details travel in the `grpc-status-details-bin` trailer, which carries its
own copy of the status code. `status.rpc()` and `status.error_details()` check
that both codes match and return `INTERNAL` if they do not. To forward the
original bytes without checking, use `status.details()`.

When the trailer is missing, `status.rpc()` returns the plain code and message.

<a id="lifecycle-metrics"></a>
<a id="5-lifecycle-metrics-and-bounded-labels"></a>

## Record metrics

Attach an observer with `Server::observer`, `Router::observer` or
`Channel::observer`. It receives events for calls, attempts, queue delay,
bytes, reconnects, rejections and cancellations.

### Use OpenTelemetry

Enable the `otel` feature and install the ready-made observer:

```rust
use pbrs_grpc::otel::Metrics;
use pbrs_grpc::{Channel, Router};

fn measure(router: Router, channel: Channel) -> (Router, Channel) {
    (router.observer(Metrics::new()), channel.observer(Metrics::new()))
}
```

`Metrics::new` uses the global meter provider. Your application installs the
OpenTelemetry SDK and exporter. Without them, nothing is exported.

#### Record connections and load balancing too

With the `otel` feature, `otel::Metrics` records calls and
`otel::channel::observe` records connections and load balancing:

```rust
use opentelemetry::global;
use pbrs_grpc::otel::{Metrics, channel, label};
use pbrs_grpc::{Channel, Status};

async fn connect() -> Result<Channel, Status> {
    let meter = global::meter("my-service");
    // For the whole process, before opening channels.
    channel::observe(&meter, &[label::LOCALITY]);
    // For the channels and servers that you give it to.
    let metrics = Metrics::with_meter(meter).with_optional_labels(&[label::CUSTOM]);
    Ok(Channel::connect_uri("dns:///backend.example:80", Default::default())
        .await?
        .observer(metrics))
}
```

- To tell calls apart by purpose, put a `TelemetryLabel` in the extensions of
  a request. It becomes `grpc.client.call.custom` once that label is on.
- `grpc.subchannel.disconnections` can say why connections end, with the
  optional label `grpc.disconnect_error`. Error codes that HTTP/2 does not
  define are reported as `GOAWAY UNKNOWN`.
- A server reports `other` as the method of a call that reached none, so
  callers cannot create new time series with made-up names.

### Send metrics somewhere else

Implement `MetricSink` and wrap it in a `BoundedMetricObserver`. You list the
methods to report, and every other path is counted under one shared label:

```rust
use pbrs_grpc::{CallLabels, CallRole, MetricLabelPolicy, OTHER_METRIC_LABEL};

let policy = MetricLabelPolicy::new(&["/hello.Greeter/SayHello"], &[])
    .expect("valid method list");
let unknown = CallLabels::new("/unknown.Service/Method", None, CallRole::Server);
assert_eq!(policy.call(&unknown).rpc(), OTHER_METRIC_LABEL);
```

Pass the policy and your sink to `BoundedMetricObserver::new`, then register
the result with `observer`. A policy holds up to 256 methods and 16 reconnect
targets, with labels up to 256 bytes. The
[telemetry module](../../pbrs-grpc/src/telemetry.rs) has a full example.

The bounded observer never forwards status messages, authorities, metadata or
payloads.

### Do not use raw paths as labels

If you implement `LifecycleObserver` yourself, you get the path and authority
exactly as the peer sent them. A client can invent as many as it likes, and
each would create a new time series. Never use `CallLabels::path()`,
`CallLabels::authority()`, `ReconnectEvent::target` or the attempt number as a
label.

The server's queue wait covers the time from admission until the call's task
starts. It does not include time in the listener or the network. Calls rejected
before admission have their own event.

<a id="propagate-w3c-trace-context"></a>

## Trace calls

Enable the `otel` feature. Install `ClientSpans` on the channel and
`ServerTracing` on the server:

```rust
use opentelemetry::{global, trace::TracerProvider as _};
use pbrs_grpc::otel::trace::{ClientSpans, ServerTracing};
use pbrs_grpc::{Channel, Router};

fn trace(router: Router, channel: Channel) -> (Router, Channel) {
    let provider = global::tracer_provider();
    (
        router.intercept(ServerTracing::new(provider.tracer("greeter-server"))),
        channel.intercept(ClientSpans::new(provider.tracer("greeter-client"))),
    )
}
```

Each call gets a client span. Each attempt, including retries and hedges, gets
a child span named `Attempt.{service}.{method}`, and the server's span sits
under that. A span ends with the final status, after any response stream.

To pass on an existing trace without recording client spans, install
`ClientTracing` instead of `ClientSpans`.

Context travels as W3C `traceparent` and `tracestate` metadata. The server
reads repeated `tracestate` fields in order and keeps up to 32 members. If a
vendor key repeats, it keeps the parent trace and drops the vendor list. A
client leaves out an invalid list and still sends `traceparent`.
OpenTelemetry Rust 0.31 also drops a member whose multi-tenant key has a
14-byte system identifier. See the
[tracing tests](../../pbrs-grpc/tests/otel_trace.rs) and the
[results against a Python peer](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-w3c-tracestate-20261207/README.md).

<a id="safe-diagnostic-formatting"></a>

## Log requests safely

`{:?}` on requests, responses, statuses, channels and metadata hides values
that came from the peer. Use it first when you investigate a problem.

By default, `Debug` output hides:

- peer addresses, certificates and Unix credentials
- unverified paths and authorities on requests and responses
- status messages, source errors and error details
- every metadata value

It keeps the status code and the names of metadata keys. A hidden field shows
as `[REDACTED]`, so you can still tell that it was set. Metadata shows at most
64 entries.

`Display` on a `Status`, and getters such as `message()` and `details()`,
return the real content. Do not log them unless you accept what a peer may have
put there.

### Show more while debugging

Build a `DiagnosticConfig` and turn on only what you need. Nothing is shown
without `with_consent(true)`, and no switch implies another.

| To show | Also set | Then use |
| --- | --- | --- |
| Peer identity, path and authority | `with_raw_identity` | `Rpc::set_diagnostic_config` on inbound calls |
| Status messages | `with_status_message` | `Status::diagnostic_debug` |
| Ordinary metadata values | `with_metadata_values` | `Metadata::safe_debug` |
| Values of sensitive keys | `with_sensitive_headers` | `Metadata::safe_debug` |
| Binary metadata values | `with_sensitive_headers` and `with_binary_metadata` | `Metadata::safe_debug` |

Shown values are cut to 256 bytes unless you raise the limit. Certificates only
ever show a count, never their bytes. `Channel`, `ConnectionInfo` and
`Outgoing` have no switch, so use their getters.

A client can put a secret under any header name. Turn metadata values on only
for a controlled investigation.

<a id="credential-refresh"></a>
<a id="6-certificate-and-trust-replacement"></a>

## Replace a certificate

`Identity::from_pem` and the other built-in constructors read certificates
once. Editing the file changes nothing. A `Channel` also keeps the settings it
was created with, even when it reconnects.

To replace a certificate:

1. Set health to not serving and wait for your load balancer to react.
   Readiness alone does not close connections.
2. Drain and stop the old listener with `serve_tls_with_shutdown`.
3. Load the new certificate, create a new `Identity` and `ServerTls`, and start
   a new listener.
4. Create new `ClientTls` and `Channel` values wherever the CA or the client
   certificate changed. Retire the old channels.
5. Test with an allowed client. Check that an untrusted CA and a missing client
   certificate are both rejected. Then set health back to serving.

If a check fails, stay not ready and roll back the same way.

Connections that were never closed keep the trust they started with. The
[TLS tests](../../pbrs-grpc/tests/tls.rs) cover a restart from TLS to mutual
TLS: an old client cannot get around the new rule by reconnecting.

To change certificates without a restart, give files to `ServerTls::builder`
and `ClientTls::builder`. They [follow the files as they change](tls.md#files-that-change).
For full control, pass your own rustls configuration
with a certificate resolver to `ServerTls::from_rustls`. New handshakes use the
new certificate. Existing connections and resumed sessions do not, so plan for
both. See [application-owned rustls configs](../decisions/caller-rustls-config.md).

## Diagnose a failed call

| Status | Likely cause |
| --- | --- |
| `UNAVAILABLE` | The client could not connect, or the connection was lost |
| `UNAUTHENTICATED` | A TLS certificate was not trusted, or a client certificate is missing |
| `DEADLINE_EXCEEDED` | The deadline passed, possibly while waiting to connect |
| `RESOURCE_EXHAUSTED` | A call, byte or message size limit was reached |
| `UNIMPLEMENTED` | The service or method is not mounted, or the compression format is not supported |

A failed protocol negotiation can appear as `UNAVAILABLE` or `INTERNAL`. Your
handlers can return any of these codes too.

`Router::add_admin_services` mounts channelz, which lists connections and call
counts for the whole process. Serve it on an address that only operators can
reach.

<a id="keepalive"></a>
<a id="tuning"></a>
<a id="3-keepalive-and-socket-tuning"></a>
<a id="http2-protocol-pings"></a>
<a id="os-level-tcp-keepalive"></a>

If idle connections drop behind a firewall or NAT gateway,
[turn on keepalive](transport-controls.md#keep-connections-alive).

<a id="testing"></a>
<a id="7-testing-with-in-memory-channels-from_io"></a>

## Test a service in memory

`Channel::from_io` connects a client to a server without opening a port, so
tests need no free address and can run in parallel.

```rust recipe=from_io
use pbrs_grpc::{Channel, Request, Server, Status};
use pbrs_grpc_example_greeter::{GreeterClient, GreeterServer, HelloRequest, MyGreeter};

pub async fn greeter_in_process() -> Result<(), Status> {
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);

    // Run server in background task
    let server = tokio::spawn(async move {
        Server::new(GreeterServer::new(MyGreeter))
            .serve_connection(server_io)
            .await
    });

    let result = async {
        let channel = Channel::from_io(client_io, "in-process").await?;
        let client = GreeterClient::new(channel);
        let mut req = HelloRequest::new();
        req.set_name("Test");
        let reply = client.say_hello(Request::new(req)).await?;
        assert_eq!(reply.get_ref().message().to_str().unwrap(), "hello Test");
        Ok(())
    }.await;
    // This one-connection fixture has no listener to drain; stop and join it.
    server.abort();
    let _ = server.await;
    result
}
```

This channel has no address, so it cannot reconnect after the connection ends.
Test retries and reconnects over a real listener.

## Next steps

- [Prepare a service for production](production-service.md)
- [Check callers and send credentials](interceptors.md)
- [Set limits and test overload](../resource-budgets.md)
