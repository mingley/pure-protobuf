# TLS certificates, trust and revocation

`ServerTls::new`, `ServerTls::mtls`, `ClientTls::webpki` and `ClientTls::ca`
take PEM text and never change. The builders on this page do the same and more:
they follow files, trust SPIFFE domains and check revocation lists.

```rust,ignore
let server = ServerTls::builder()
    .identity_files("/etc/tls/tls.crt", "/etc/tls/tls.key")
    .client_ca_file("/etc/tls/ca.crt")
    .build()
    .await?;

let client = ClientTls::builder("orders.example.org")
    .ca_file("/etc/tls/ca.crt")
    .identity_files("/etc/tls/tls.crt", "/etc/tls/tls.key")
    .build()
    .await?;
```

A server that has a source of client certificates requires them. Add
`client_certificate_optional()` to let anonymous clients in as well. A client
without a source of trust uses Mozilla's roots.

`build` reads the files once, so a wrong path fails at startup. Settings that
contradict each other, such as two sources of trust, are errors.

## Files that change

A new connection reads the files again once they are ten minutes old. Change
that with `refresh_interval`. Open connections keep what they started with.

- A certificate and its key change together. If the two do not match, or one
  cannot be read, the previous pair stays in use.
- Trusted certificates change independently of the pair, with the same rule.
- After a failed reading, the next connection tries again. Each failure is
  logged with `tracing`.
- Sessions from before a change are not resumed after it.

Replace a file by renaming a new one over it. Kubernetes secret mounts do this.

## SPIFFE trust domains

With one CA for everything, any workload it certifies can claim any SPIFFE ID.
A bundle map keeps trust domains apart. A peer that names
`spiffe://a.example/app` must have a certificate from the bundle of
`a.example`.

```rust,ignore
let client = ClientTls::builder("orders.example.org")
    .spiffe_bundles_file("/run/spiffe/bundles.json")
    .spiffe_id("spiffe://example.org/orders")
    .identity_files("/run/spiffe/svid.pem", "/run/spiffe/svid.key")
    .build()
    .await?;
```

```json
{
  "trust_domains": {
    "example.org": {
      "spiffe_sequence": 12,
      "keys": [{"kty": "EC", "use": "x509-svid", "x5c": ["<base64 DER>"]}]
    }
  }
}
```

A peer's certificate must have exactly one URI name, and it must be a valid
SPIFFE ID. A server must also have a certificate for the server name, unless
you say which IDs to expect with `spiffe_id`. A server narrows its clients with
`client_spiffe_id`, or for each call with an
[authorization policy](production-service.md#tls).

One invalid entry rejects the whole file, and the last good map stays in use.
An empty map is valid and accepts nobody. `SpiffeBundleMap::from_json` takes a
map from elsewhere. xDS reads one from
[`spiffe_trust_bundle_map_file`](xds.md#credentials).

## Revocation

```rust,ignore
let crls = DirectoryCrlProvider::builder("/etc/crls")
    .refresh_interval(Duration::from_secs(600))
    .on_error(|error| alert(error))
    .start()?;

let server = ServerTls::builder()
    .identity_files("/etc/tls/tls.crt", "/etc/tls/tls.key")
    .client_ca_file("/etc/tls/ca.crt")
    .crls(Arc::new(crls), RevocationPolicy::new())
    .build()
    .await?;
```

Every certificate in the peer's chain is checked, except the trusted one it
ends at. The directory holds CRLs in PEM or DER, under any names. It is read
on a separate thread, never during a handshake. If a file cannot be read, the
list it held before stays in use and `on_error` hears about it. A list whose
file is gone is dropped once every other file can be read. An issuer may split
its list by scope, such as leaves and CA certificates. All the parts are used.

`RevocationPolicy::new()` refuses a certificate unless a current list says
that it is good. Two settings relax it:

| Setting | Effect |
|---|---|
| `allow_undetermined(true)` | Accept a certificate whose issuer has no list |
| `allow_expired_crls(true)` | Keep using a list after its `nextUpdate`, as other gRPC implementations do |

Neither accepts a revoked certificate, or a list with a bad signature.

`StaticCrlProvider` takes lists you already have. Implement `CrlProvider` to
get them from elsewhere. Connections that check revocation do not resume
sessions, because a resumed handshake has no certificate to check. Each new
connection is a full handshake.

## Watch handshakes

`observe_handshakes` reports each handshake once, with a result from
[gRFC A118](https://github.com/grpc/proposal/blob/master/A118-tls-telemetry.md)
such as `CERTIFICATE_EXPIRED` or `HANDSHAKE_TIMEOUT`:

```rust,ignore
let tls = tls.observe_handshakes(|event| {
    if let Some(error) = &event.error {
        eprintln!("{}: {error}", event.result.as_str());
    }
});
```

With the `otel` feature, `Metrics` counts them:

```rust,ignore
let metrics = Metrics::new().with_optional_labels(&[label::TLS_RESUMED]);
let server = metrics.count_server_handshakes(server);
let client = metrics.count_client_handshakes(client);
```

| Counter | Labels | Optional labels |
|---|---|---|
| `grpc.client.tls.handshakes` | `grpc.tls.handshake.result`, `grpc.target` | `grpc.tls.handshake.resumed`, `grpc.lb.backend_service` |
| `grpc.server.tls.handshakes` | `grpc.tls.handshake.result` | `grpc.tls.handshake.resumed` |

In TLS 1.3 a client finishes before the server has checked its certificate. If
the server refuses it, the server reports the reason. The client may report a
success, followed by a connection that closes.

`with_handshake_observer` has the version, cipher suite and other details of
successful handshakes.
