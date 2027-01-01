# Prepare a service for production

Work through this checklist before a `pbrs-grpc` service takes real traffic.
It covers the settings that have no safe default, TLS, readiness, overload and
shutdown. A runnable demo at the end shows each behavior on your machine.

**On this page**

- [Checklist](#checklist)
- [Choose your settings](#choose-your-settings)
- [Turn on TLS or mutual TLS](#turn-on-tls-or-mutual-tls)
- [Bound the time of every call](#bound-the-time-of-every-call)
- [Shut down gracefully](#shut-down-gracefully)
- [Run the demo](#run-the-demo)
- [Choose what to expose](#choose-what-to-expose)
- [Use Unix sockets or in-memory connections](#use-unix-sockets-or-in-memory-connections)
- [Compress messages](#compress-messages)

## Checklist

1. Cap connections, active calls and message sizes.
2. Give every call a deadline, on the client and on the server.
3. Turn on TLS. Decide which callers may use which methods.
4. Mount health checks, and leave room for probes under the call limit.
5. Drain on shutdown, after your load balancer has seen the service go not ready.
6. Retry only calls that are [safe to repeat](../service-config.md).
7. Keep reflection and channelz off public listeners.
8. Load test with slow readers, then check that memory returns to normal. See
   [resource budgets](../resource-budgets.md).

## Choose your settings

These are the settings to decide on before going live. The first group has no
limit until you set one.

| Server setting | Default | How to choose |
| --- | --- | --- |
| `max_concurrent_connections` | Unlimited | Expected clients plus headroom. Extra sockets are closed. |
| `max_concurrent_rpcs` | Unlimited | What your handlers can sustain. Extra calls get `RESOURCE_EXHAUSTED`. |
| `max_encoding_message_size` | Unlimited | The largest reply you mean to send. |
| `timeout` | None | Longer than your slowest valid call. |
| `byte_budget` | Unlimited | A cap on tracked outgoing bytes. |

These settings have defaults. Lower them when memory is tight.

| Server setting | Default | What it bounds |
| --- | --- | --- |
| `max_decoding_message_size` | 4 MiB | One incoming message, before and after decompression |
| `max_concurrent_streams` | 256 | Streams a peer can open on each connection |
| `initial_connection_window_size` | 16 MiB | Unread bytes for each connection |
| `initial_stream_window_size` | 8 MiB | Unread bytes for each stream |
| `max_send_buffer_size` | 1 MiB | Queued bytes for each stream. One message may pass it, up to three times over |
| `max_header_list_size` | 16 KiB | Decoded headers |
| `handshake_timeout` | 20 s | The TLS stage and the HTTP/2 stage, each |
| `max_connection_age_grace` | 10 s | Time for active calls to finish on shutdown |

Connection age and idle limits are off by default. Set `max_connection_age`
when clients must reconnect from time to time, for example to spread over new
servers.

On the client, start with these:

| Client setting | Default | How to choose |
| --- | --- | --- |
| `timeout` | None | A default deadline for calls that set none |
| `connect_timeout` | 20 s | The whole dial, including TLS |
| `max_concurrent_rpcs` | Unlimited | A cap for this channel and its clones |
| `stream_buffer` | 16 messages | Queued upload messages for each stream |
| `keep_alive_interval` | Off | Set it when [idle connections get dropped](transport-controls.md#keep-connections-alive) |

**These limits do not cap process memory.** TLS and socket buffers, HTTP/2
receive buffers and your handlers use memory outside them. See
[resource budgets](../resource-budgets.md) for a memory model.

This service sets the limits, serves TLS, reports health and drains on
`SIGTERM`:

```rust
use pbrs_grpc::{health, Identity, Router, ServerConfig, ServerTls, Service};
use std::time::Duration;
use tokio::signal::unix::{signal, SignalKind};

async fn run<S: Service>(greeter: S) -> Result<(), Box<dyn std::error::Error>> {
    let config = ServerConfig::new()
        .max_concurrent_connections(1_000)
        .max_concurrent_rpcs(500)
        .max_encoding_message_size(4 * 1024 * 1024)
        .timeout(Duration::from_secs(30))
        .max_connection_age_grace(Duration::from_secs(20));

    let identity = Identity::from_pem(
        std::fs::read("/etc/tls/server.pem")?,
        std::fs::read("/etc/tls/server.key")?,
    )?;

    let (health_service, health) = health::service();
    health.set_serving(S::NAME);

    let mut terminate = signal(SignalKind::terminate())?;
    let shutdown = async move {
        terminate.recv().await;
        health.shutdown(); // Report NOT_SERVING.
        tokio::time::sleep(Duration::from_secs(5)).await; // Let the load balancer notice.
    };

    Router::new()
        .config(config)
        .add_service(greeter)
        .add_service(health_service)
        .serve_tls_until_shutdown("0.0.0.0:50051".parse()?, shutdown, ServerTls::new(identity)?)
        .await?;
    Ok(())
}
```

It needs Tokio's `signal` feature. The numbers are placeholders. Replace them
with values from your own load tests.

Start it with `run(GreeterServer::new(MyGreeter)).await?`, and connect with the
certificate authority that signed the server's certificate:

```rust
use pbrs_grpc::ClientTls;

let tls = ClientTls::ca("greeter.example.com", std::fs::read("ca.pem")?)?;
let client = GreeterClient::connect_tls("greeter.example.com:50051", tls).await?;
```

<a id="tls"></a>
<a id="1-run-the-tls-and-mtls-recipes"></a>

## Turn on TLS or mutual TLS

| You want | Server | Client |
| --- | --- | --- |
| TLS | `ServerTls::new(identity)` | `ClientTls::webpki(name)` for public roots, or `ClientTls::ca(name, ca_pem)` |
| Client certificates required | `ServerTls::mtls(identity, client_ca_pem)` | `ClientTls::ca_mtls` |
| Client certificates optional | `ServerTls::optional_mtls(identity, client_ca_pem)` | Any of the above |

With optional mutual TLS, a client without a certificate is accepted and has no
peer identity. A client that presents one must chain to your CA.

The client checks the server's certificate against the name you pass, not the
address it dials. TLS requires ALPN `h2`. There is no equivalent of Tonic's
`assume_http2` that skips it.

### Authorize callers

TLS alone lets any client connect. Mutual TLS proves that a client holds a
certificate from your CA. Neither says which methods the client may call.

Read the verified certificate chain from `Request::peer_identity` or
`Rpc::peer_identity`, or attach an
[authorization policy](interceptors.md#authorize-calls-with-a-policy). Keep the
service on loopback until that is in place.

### Manage certificates

- Use a maintained CA and an identity for the service's real DNS name.
- Restrict who can read the private keys.
- Plan renewal. Give files to the [TLS builders](tls.md#files-that-change) to
  follow new certificates without a restart. Constructors that take PEM text
  read it once. See [replace a certificate](operations.md#credential-refresh).
- To trust the operating system's roots, enable the `native-roots` feature and
  use `ClientTls::native_roots`.
- `key_log_file()` writes session secrets for packet decryption. Never enable
  it in production.

### Use TLS on other processors

The built-in constructors work on x86-64 and AArch64. On other targets they
return `UNIMPLEMENTED`. Plaintext still works there.

For TLS on another target, build a rustls configuration with a crypto provider
that supports it. Pass it to `ClientTls::from_rustls` or
`ServerTls::from_rustls`. Both configurations must advertise `h2`, and yours
must authenticate the peer: the wrapper cannot check a custom verifier, and
disabling verification is unsupported. See
[application-owned rustls configs](../decisions/caller-rustls-config.md) and
the [i686 example](../../pbrs-grpc/tests/portable-caller/README.md).

<a id="deadlines"></a>
<a id="timeouts"></a>
<a id="wait-for-ready"></a>
<a id="2-bound-connections-bytes-streams-and-time"></a>

## Bound the time of every call

| Setting | Covers |
| --- | --- |
| `Request::set_timeout` | One call. The server sees it too. |
| `ChannelConfig::timeout` | Calls that set no timeout of their own |
| `ServerConfig::timeout` | Every call to this server. The shortest deadline wins. |
| `ChannelConfig::connect_timeout` | Dialing only, never the handler |

By default a call fails as soon as the connection attempt fails. If you enable
`wait_for_ready`, the call waits for a connection instead. Always give such a
call a deadline, or it can wait forever.

A deadline ends the call. It does not stop tasks that your handler spawned.
Tie those to `Request::cancelled()`.

<a id="graceful-shutdown"></a>
<a id="connection-age"></a>
<a id="3-readiness-overload-and-graceful-drain"></a>

## Shut down gracefully

1. Call `HealthReporter::shutdown()`. Every name the service reports becomes
   `NOT_SERVING`. The server still accepts calls.
2. Wait until your load balancer has seen the change.
3. Resolve the shutdown future. The server stops accepting connections and
   sends HTTP/2 GOAWAY. Active calls get `max_connection_age_grace` to finish.
   Whatever remains is then cancelled.
4. Await the serve call and handle its result. Dropping it, or aborting its
   task, skips the graceful drain.

Allow more time than the grace period before your platform kills the process.
Your own cleanup runs after the drain.

### Handle overload

Calls over `max_concurrent_rpcs` fail with `RESOURCE_EXHAUSTED` before your
handler runs. **Health probes count too**, so a server at its limit can fail a
probe. Set the limit above what your handlers use, or give probes their own
listener.

<a id="run-the-demo"></a>

## Run the demo

The [greeter's production recipe](../../examples/greeter/src/production.rs)
sets explicit limits, serves TLS and exercises the lifecycle above. Run it from
the repository root. You need `protoc`:

```bash
cargo run --locked -p pbrs-grpc-example-greeter -- --tls-demo pbrs-grpc/tests/tls_data
cargo run --locked -p pbrs-grpc-example-greeter -- --mtls-demo pbrs-grpc/tests/tls_data
```

| Mode | Success output |
| --- | --- |
| TLS | `[Tls] overload, readiness and bounded drain verified` |
| Mutual TLS | `[Mtls] overload, readiness and bounded drain verified` |

A failure exits with a nonzero code. The demo needs x86-64 or AArch64, because
it uses the built-in TLS provider.

**The certificates in that folder are public.** Their private keys are in the
repository. Never use them, their CA or the `localhost` identity in a
deployment.

The demo checks that:

1. A client with the wrong CA is rejected. In the mutual TLS mode, so is a
   client without a certificate. Both fail with `UNAUTHENTICATED`.
2. While an upload holds the only call slot, the next call gets
   `RESOURCE_EXHAUSTED: too many concurrent RPCs`. A later call succeeds.
3. After readiness turns off and shutdown starts, the server refuses new
   connections. It stops within two seconds even with an upload still open.
4. No stream tasks or tracked bytes remain.

Its limits are deliberately tiny so that these cases are easy to trigger. For
example, it allows one active call and 1 KiB messages. Do not copy the values.

<a id="router"></a>
<a id="4-routing-and-reflection-exposure"></a>

## Choose what to expose

Mount every service on one `Router`. A call to a service you did not mount
returns `UNIMPLEMENTED`.

Services on a router can have settings of their own:

```rust
use pbrs_grpc::{Router, Service, ServerConfig, Server};
use std::time::Duration;

fn routes(uploads: impl Service, orders: impl Service) -> Router {
    let large = ServerConfig::new()
        .max_decoding_message_size(64 << 20)
        .timeout(Duration::from_secs(60));
    Router::new()
        .max_decoding_message_size(1 << 20)
        .add_service(Server::new(uploads).config(large))
        .add_service(orders)
}
```

Generated servers such as `GreeterServer` have the same setters. These settings
apply per service: message limits, timeout, RPC cap, send buffer and
compression. Windows, keepalive, connection limits and the rest apply to
connections, which all services share, so set them on the router. Serving fails
with `FAILED_PRECONDITION` if a service has a different value for one of them.

The demo mounts the greeter and health, but not reflection. Reflection shows
your service names and message definitions to anyone who can call it. TLS does
not change that. If you need it, decide who may use it and
[enforce that with a policy](interceptors.md#authorize-calls-with-a-policy).

<a id="unix-sockets"></a>
<a id="in-process"></a>
<a id="5-other-transports"></a>

## Use Unix sockets or in-memory connections

For processes on one machine, serve with `serve_unix_unlink` and connect with
`Channel::connect_unix`. `serve_unix_unlink` removes a socket file left by a
crash, but not one that another process is using.

For tests and in-process calls, pair `serve_connection` with `Channel::from_io`.
See [test a service in memory](operations.md#testing).

Neither path uses TLS. File permissions and Unix peer credentials do not
replace certificates and an authorization policy. The
[lifecycle tests](../../pbrs-grpc/tests/lifecycle.rs) show both transports.

<a id="compression"></a>
<a id="6-compression"></a>

## Compress messages

The server and client accept gzip and deflate by default. Zstandard needs the
`zstd` feature.

Outgoing compression is off. Turn it on with
`ServerConfig::send_compressed(true)` or `ChannelConfig::send_compressed(true)`,
and pick the format with `compression_algorithm`. It costs CPU, so measure with
your own payloads. Outgoing size limits apply before compression.

## Next steps

- [Add health checks, metrics and traces](operations.md)
- [Budget memory and test recovery](../resource-budgets.md)
- [Set retries and method timeouts](../service-config.md)
- [Check compatibility and deployment limits](../status.md)
