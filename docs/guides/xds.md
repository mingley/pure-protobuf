# Route calls with xDS

An `xds:` channel asks a control plane where to send each call. The control
plane supplies the routes, clusters, endpoints and load balancing policies,
and can change them while the channel is in use.

Enable the feature:

```toml
pbrs-grpc = { version = "0.1", features = ["xds"] }
```

The feature adds one dependency, the pure Rust `regex` crate. Without it, `xds:` targets are rejected.

## Connect

Point `GRPC_XDS_BOOTSTRAP` at a bootstrap file, or put the document itself in
`GRPC_XDS_BOOTSTRAP_CONFIG`:

```json
{
  "xds_servers": [{
    "server_uri": "control-plane.example:18000",
    "channel_creds": [{"type": "insecure"}]
  }],
  "node": {"id": "client-1"}
}
```

Then connect to the service by name:

```rust,ignore
let channel = Channel::connect_uri("xds:///greeter.example", ResolverConfig::static_only()).await?;
let client = GreeterClient::new(channel);
```

To supply the document from code, use `XdsBootstrap::from_json` with
`ResolverConfig::with_xds_bootstrap`. A complete client is in
[`examples/xds_client.rs`](../../pbrs-grpc/examples/xds_client.rs).

`connect_uri` waits for the first configuration. If the control plane is
unreachable or does not know the service, it still returns a channel. Calls
then fail with `UNAVAILABLE` and the reason, and recover when the control
plane does. After that, losing the control plane leaves the last
configuration in place.

## Credentials

The bootstrap `channel_creds` protect the connection to the control plane.
`insecure` and `tls` are supported. `tls` reads `ca_certificate_file`,
`certificate_file` and `private_key_file`, and uses the bundled public roots
when no CA file is set. Files are read again for every new connection.

Connections to backends use what you connect with: plaintext for
`connect_uri`, or your TLS settings for `connect_tls_uri`. A cluster that
configures `transport_socket` is rejected, so a request to it fails rather
than going out in plaintext.

## Limits

- A regular expression may compile to at most 1 MiB. A resource with a larger
  or invalid one is rejected, and the last good version stays in use.
- Load is not reported to the control plane (LRS).
- tonic clients cannot run over an `xds:` channel. Native clients can.
- Circuit breaking and drops do not apply to aggregate clusters.
- LOGICAL_DNS clusters need DNS bounds from `ResolverConfig::with_dns`.
- Servers cannot get their configuration from xDS.

The [gRFC matrix](../grfc.md) lists the state of each xDS proposal.
