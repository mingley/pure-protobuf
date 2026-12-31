# Security

| You want to | Go to |
| --- | --- |
| Report a vulnerability in private | [Security policy](../SECURITY.md) |
| Secure a service you are deploying | [TLS and authorization](guides/production-service.md#tls) |
| Protect a server from overload | [Resource budgets](resource-budgets.md) |
| Check the dependencies of this repository | [Dependency checks](#dependency-checks), below |
| Review the unsafe code | [Unsafe invariants](unsafe-invariants.md) |

<a id="security-checks"></a>

## Dependency checks

The workspace keeps supply-chain checks local and CI-friendly:

```bash
cargo audit
cargo deny --workspace --all-features check
```

`deny.toml` rejects RustSec vulnerability and unsoundness advisories, yanked
crates, unknown registries, and all git sources. License checks allow the
licenses already present in the workspace dependency graph: MIT, Apache-2.0,
BSD-3-Clause, ISC, Unicode-3.0, and Zlib. The existing `webpki-roots` dependency is
the only per-crate exception because its Mozilla root store is distributed as
`CDLA-Permissive-2.0`.

## Workspace dependency audit, December 11, 2026

Cargo Deny 0.22.3 reported 13 advisories on the `b66cb68` workspace lockfile.
Seven patch updates cleared the advisory check. The bans, licenses and sources
checks passed on both lockfiles. The graph retained its 173 package records
and all dependency edges. Cargo Deny reported the existing duplicate versions
of `hashbrown` and `syn` as warnings. [RustSec database used for this check](https://github.com/RustSec/advisory-db/tree/9af89d8dc6de67777f9d58b78106c8add835ea2b)

| Locked package | Previous | Verified patch |
| --- | --- | --- |
| `pulldown-cmark` | 0.13.4 | 0.13.6 |
| `rustls` | 0.23.45 | 0.23.46 |
| `rustls-webpki` | 0.103.15 | 0.103.16 |
| `ruzstd` | 0.9.0 | 0.9.1 |
| `serde_json` | 1.0.151 | 1.0.157 |
| `tokio` | 1.53.1 | 1.53.3 |
| `webpki-roots` | 1.0.9 | 1.0.10 |

With this lockfile, the core and default native gRPC libraries compiled on Rust
1.85, the native DNS regressions passed there, and the Tonic adapter passed its
tests on Rust 1.88. Native gRPC with `zstd` compiled on its Rust 1.87 minimum
and on stable Rust 1.100.1. Native TLS and compression RPC tests ran on the
repository's pinned Rust 1.100.0.

Run the Cargo Deny command above from the repository root to check the current
database. Applications that use the crates and standalone benchmark workspaces
resolve dependencies through their own lockfiles.

For release and maintenance expectations, see the
[support policy](support-policy.md).
