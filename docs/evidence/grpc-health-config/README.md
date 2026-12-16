# DNS health configuration and the last valid method policy

December 16, 2026 · [`5267e0a`](https://github.com/mingley/pure-protobuf/commit/5267e0a2ef40582fc80e7190aefe0085dc21ea82) · [gRFC A17](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A17-client-side-health-checking.md)

On `d42169f` a malformed `healthCheckConfig` could replace a working DNS
service config. When the resolver switched servers, a request exceeding
the previous 16-byte method cap reached the new server. The [resolver
tests](../../../pbrs-grpc/tests/resolver.rs) now verify rejection on
startup, retention of the cap across a bad update and recovery on a
valid update.

| JSON member | Native channel behavior |
| --- | --- |
| Missing or null `healthCheckConfig` | No health watch |
| Empty object, or missing, empty or null `serviceName` | Opt in to server-wide health checking |
| Object with a nonempty `serviceName` | Opt in for that service |
| Array, scalar or a non-null name of the wrong type | Invalid configuration |

The channel-wide switch can still disable checks. Existing subchannels
take their policy at dial. This work does not change live picker handoff.

`ServiceConfig::parse` and [grpc-go's public
client](main.go) agreed on acceptance of [11 inputs](result.log). The
Go 1.25.3 probe used [grpc-go `dd51b1c`](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/service_config.go#L158-L185)
without dialing. The DNS update and live Watch checks are Rust tests.
The object opt-in follows the peer and existing native behavior. The
A17 draft's omitted-name wording differs. See the [feature
matrix](../../grfc.md) for remaining gaps.

## Reproduce

```sh
cargo test --locked -p pbrs-grpc --lib health_check_config_requires_an_object_for_opt_in
cargo test --locked -p pbrs-grpc --test resolver --test lb_health
d=$(mktemp -d)
cp docs/evidence/grpc-a2-dns-20261208/go.mod docs/evidence/grpc-a2-dns-20261208/go.sum "$d/"
cp docs/evidence/grpc-health-config/main.go "$d/"
(cd "$d" && go run -mod=readonly main.go)
```
