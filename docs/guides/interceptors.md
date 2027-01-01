# Use interceptors, metadata and credentials

Interceptors run code around every call. Use them to send credentials, check
callers, set defaults and pass values to your handlers. This page also covers
metadata, which carries values between client and server.

**On this page**

- [Choose where your code runs](#choose-where-your-code-runs)
- [Read and write metadata](#read-and-write-metadata)
- [Send a token with every call](#send-a-token-with-every-call)
- [Set defaults for outgoing calls](#set-defaults-for-outgoing-calls)
- [Check callers before the handler](#check-callers-before-the-handler)
- [Authorize calls with a policy](#authorize-calls-with-a-policy)
- [Pass values to a handler](#pass-values-to-a-handler)
- [Change a response](#change-a-response)

<a id="1-interceptor-lifecycle-overview"></a>

## Choose where your code runs

| You want to | Attach with | It runs |
| --- | --- | --- |
| Change outgoing calls | `Channel::intercept` | When the client creates the call, before it opens a stream |
| Send credentials | `Channel::call_credentials` | After client interceptors, before the stream opens |
| Check incoming calls | `Server::intercept`, `Router::intercept` | After the headers arrive, before the handler reads the body |
| Change responses | `on_response` on a server, router or channel | After the handler returns `Ok`, or after the client receives a successful response |

Attach as many as you like. They run in the order you add them. A closure or a
plain function works for everything except credentials.

To cover one service in a router, call `.intercept()` on that service instead.
[Tower layers](../grpc.md#tower-and-custom-codecs) can wrap one service too.
Return `Err(Status)` from any of them to fail the call.

<a id="metadata"></a>
<a id="2-metadata-handling-ascii-vs-binary"></a>
<a id="reading-and-writing-metadata"></a>

## Read and write metadata

Metadata travels as HTTP/2 headers and trailers. There are two kinds:

- **Text.** Keys such as `authorization` or `x-request-id` hold ASCII text.
- **Binary.** Keys that end in `-bin` hold any bytes. The library encodes and
  decodes them for you.

```rust
use pbrs_grpc::{Request, Status};

fn send<T>(payload: T) -> Result<Request<T>, Status> {
    let mut request = Request::new(payload);
    request.metadata_mut().insert("x-request-id", "req-12345")?;
    request.metadata_mut().insert_bin("auth-token-bin", [0x01, 0x02, 0x03])?;
    Ok(request)
}

fn receive<T>(request: &Request<T>) -> (Option<&str>, Option<Vec<u8>>) {
    (
        request.metadata().get("x-request-id"),
        request.metadata().get_bin("auth-token-bin"),
    )
}
```

`insert` keeps earlier values of the same key. Use `set` or `set_bin` to
replace them, and `get_all` or `get_all_bin` to read repeats.

Protocol keys such as `content-type`, `te` and `grpc-*` are reserved. Writing
one returns `INVALID_ARGUMENT`.

Use `get` for text keys and `get_bin` for binary keys. The read methods do not
check the suffix, so `get` on a `-bin` key returns the encoded text. To see a
malformed or still encoded value, use `get_raw`. `mark_sensitive` does not hide
raw values, so do not log them unless you mean to.

## Send a token with every call

Use `call_credentials` for tokens. It caches the token, renews it before it
expires, and shares one refresh between waiting calls.

```rust
use pbrs_grpc::{AccessToken, BearerCredentials, Channel, Status};
use std::time::Duration;

async fn fetch_token() -> Result<(String, u64), Status> {
    // Ask your identity provider for a token and its lifetime in seconds.
    Ok(("token".to_owned(), 3600))
}

fn with_token(channel: Channel) -> Channel {
    channel.call_credentials(BearerCredentials::refreshing(|| async {
        let (token, seconds) = fetch_token().await?;
        Ok(AccessToken::new(token).expires_in(Duration::from_secs(seconds)))
    }))
}
```

The channel must use TLS. Calls on a plaintext connection fail, so a token
cannot leak. If fetching fails, the call fails too. It is never sent without
its credentials.

- `BearerCredentials::fixed` sends a token that does not change.
- `BearerCredentials::jwt_file` reads a token from a file, such as a projected
  Kubernetes token.
- Implement `CallCredentials` for anything else.

<a id="3-client-interceptors-and-outgoing-overlays"></a>
<a id="supported-outgoing-overlays"></a>

## Set defaults for outgoing calls

A client interceptor can change one call before it is sent. Check whether the
caller already chose a value before you overwrite it.

```rust
use pbrs_grpc::{Channel, Outgoing, Status};
use std::time::Duration;

async fn connect() -> Result<Channel, Status> {
    let channel = Channel::connect("127.0.0.1:50051").await?;
    Ok(channel.intercept(|call: &mut Outgoing| {
        call.metadata_mut().set("x-region", "eu-west")?;
        if call.timeout().is_none() {
            call.set_timeout(Duration::from_secs(5));
        }
        if !call.user_agent_is_set() {
            call.set_user_agent("inventory/1.0")?;
        }
        Ok(())
    }))
}
```

| Setting | Effect on this call |
| --- | --- |
| `set_timeout` | Sets the deadline |
| `set_wait_for_ready` | Waits for a connection, or fails at once |
| `set_compress` | Compresses the request, or sends it plain |
| `set_user_agent` | Puts your text before the default user agent |

The interceptor runs once per call, not once per retry.

<a id="4-server-inbound-interceptors-authentication-example"></a>

## Check callers before the handler

A server interceptor can reject a call before the handler sees it.

```rust
use pbrs_grpc::{Rpc, Server, Service, Status};

fn require_token(rpc: &mut Rpc) -> Result<(), Status> {
    match rpc.metadata().get("authorization") {
        Some("Bearer valid-token") => Ok(()),
        _ => Err(Status::unauthenticated("missing or invalid token")),
    }
}

async fn run<S: Service>(service: S) -> Result<(), Box<dyn std::error::Error>> {
    Server::new(service)
        .intercept(require_token)
        .serve("127.0.0.1:50051".parse()?)
        .await?;
    Ok(())
}
```

Replace the fixed string with your own token check. The interceptor is not
async, so do slow work such as fetching keys in the background.

An interceptor can also read `rpc.peer_identity()` for a client certificate,
shorten the deadline with `rpc.set_timeout`, and edit metadata.

## Authorize calls with a policy

An authorization policy decides who may call which method. Rules in
`deny_rules` are checked first, then `allow_rules`. A call that matches nothing
is denied with `PERMISSION_DENIED`.

```rust
use pbrs_grpc::authz::StaticDataProvider;
use pbrs_grpc::{Router, Service};

fn protected<S: Service>(service: S) -> Result<Router, Box<dyn std::error::Error>> {
    let policy = StaticDataProvider::new(
        r#"{
            "name": "greeter",
            "allow_rules": [{
                "name": "frontend-may-greet",
                "source": {"principals": ["frontend.example"]},
                "request": {"paths": ["/hello.Greeter/*"]}
            }]
        }"#,
    )?;
    Ok(Router::new().add_service(service).authorization_policy(policy))
}
```

A principal is a name from the caller's verified certificate, so a policy with
principals needs [mutual TLS](production-service.md#tls). Rules can also match
request headers. An invalid policy is an error when you load it. Use
`FileWatcherProvider` to reload the policy from a file. The
[`authz` module](../../pbrs-grpc/src/authz.rs) documents the format.

<a id="5-request-and-response-extensions"></a>

## Pass values to a handler

Extensions hold Rust values that stay in the process. Insert one in an
interceptor and read it in the handler.

```rust
use pbrs_grpc::{Request, Rpc, Status};

#[derive(Clone, Debug)]
struct User {
    id: u64,
}

fn identify(rpc: &mut Rpc) -> Result<(), Status> {
    rpc.extensions_mut().insert(User { id: 42 });
    Ok(())
}

// Call this from any handler.
fn current_user<T>(request: &Request<T>) -> Result<&User, Status> {
    request
        .extensions()
        .get::<User>()
        .ok_or_else(|| Status::unauthenticated("no user"))
}
```

<a id="response-interceptors"></a>

## Change a response

`on_response` can add headers and trailers or replace a success with an error.

```rust
use pbrs_grpc::{ResponseParts, Router, Status};

fn stamp(parts: &mut ResponseParts) -> Result<(), Status> {
    parts.metadata_mut().insert("x-served-by", "blue")?;
    Ok(())
}

fn stamped(router: Router) -> Router {
    router.on_response(stamp)
}
```

**It does not run when the handler returns an error.** It also runs before any
streamed reply is sent, so it cannot see how a stream ends. To record outcomes,
use a [lifecycle observer](operations.md#lifecycle-metrics).

On a client, `Channel::on_response` runs when a successful response arrives.
For a response stream that means the initial headers. Read the stream to get
its final status.

## Next steps

- [Turn on mutual TLS](production-service.md#tls)
- [Record metrics and traces](operations.md#lifecycle-metrics)
- [Use Tower middleware](../grpc.md#tower-and-custom-codecs)
- [Compare with Tonic interceptors](comparison.md)
