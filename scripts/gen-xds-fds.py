#!/usr/bin/env python3
"""Regenerate pbrs-grpc/proto/xds/client.fds from the Envoy API protos.

The xDS client reads a small part of the Envoy v3 API. Compiling the full
import closure would generate several megabytes of Rust, so this script keeps
only the messages and fields listed in KEEP. Names and field numbers come from
the source protos, so the result stays wire compatible. Fields that are not
listed decode as unknown fields.

Usage:
  pip install grpcio-tools
  scripts/gen-xds-fds.py --root <dir> [--root <dir> ...]

Pass one --root per proto import directory: the Envoy data-plane-api, cncf/xds,
googleapis, protoc-gen-validate, opentelemetry-proto, client_model and cel-spec
trees. The source release is recorded in pbrs-grpc/proto/xds/client.PIN.
"""

import argparse
import pathlib
import subprocess
import sys
import tempfile

from google.protobuf import descriptor_pb2 as d

SOURCES = """
envoy/service/discovery/v3/ads.proto
envoy/service/load_stats/v3/lrs.proto
envoy/service/status/v3/csds.proto
envoy/config/listener/v3/listener.proto
envoy/config/route/v3/route.proto
envoy/config/cluster/v3/cluster.proto
envoy/config/endpoint/v3/endpoint.proto
envoy/extensions/filters/network/http_connection_manager/v3/http_connection_manager.proto
envoy/extensions/filters/http/router/v3/router.proto
envoy/extensions/filters/http/fault/v3/fault.proto
envoy/extensions/filters/common/fault/v3/fault.proto
envoy/extensions/filters/http/rbac/v3/rbac.proto
envoy/extensions/filters/http/stateful_session/v3/stateful_session.proto
envoy/extensions/http/stateful_session/cookie/v3/cookie.proto
envoy/extensions/rbac/audit_loggers/stream/v3/stream.proto
envoy/extensions/transport_sockets/tls/v3/tls.proto
envoy/extensions/clusters/aggregate/v3/cluster.proto
envoy/extensions/load_balancing_policies/round_robin/v3/round_robin.proto
envoy/extensions/load_balancing_policies/wrr_locality/v3/wrr_locality.proto
envoy/extensions/load_balancing_policies/least_request/v3/least_request.proto
envoy/extensions/load_balancing_policies/ring_hash/v3/ring_hash.proto
envoy/extensions/load_balancing_policies/pick_first/v3/pick_first.proto
envoy/extensions/load_balancing_policies/client_side_weighted_round_robin/v3/client_side_weighted_round_robin.proto
xds/type/v3/typed_struct.proto
udpa/type/v1/typed_struct.proto
""".split()

# Message -> fields. "*" keeps every field. A package key followed by ":" sets
# the prefix for the lines below it.
KEEP = """
envoy.service.discovery.v3:
  DiscoveryRequest version_info node resource_names type_url response_nonce error_detail
  DiscoveryResponse version_info resources type_url nonce control_plane
  Resource name resource
  AggregatedDiscoveryService StreamAggregatedResources
envoy.service.load_stats.v3:
  LoadStatsRequest node cluster_stats
  LoadStatsResponse clusters send_all_clusters load_reporting_interval
  LoadReportingService StreamLoadStats
envoy.service.status.v3:
  ClientStatusRequest node_matchers node exclude_resource_contents
  ClientConfig node generic_xds_configs client_scope
  ClientConfig.GenericXdsConfig type_url name version_info xds_config last_updated client_status error_state
  ClientStatusResponse config
  ClientStatusDiscoveryService StreamClientStatus FetchClientStatus
envoy.admin.v3:
  UpdateFailureState last_update_attempt details version_info
envoy.config.core.v3:
  Node id cluster metadata locality user_agent_name user_agent_version client_features
  Locality region zone sub_zone
  ControlPlane identifier
  Address socket_address
  SocketAddress protocol address port_value
  HealthStatusSet statuses
  Metadata filter_metadata typed_filter_metadata
  RuntimeFractionalPercent default_value
  AggregatedConfigSource
  SelfConfigSource
  ConfigSource ads self
  TransportSocket name typed_config
  TypedExtensionConfig name typed_config
  HttpProtocolOptions max_stream_duration
  CidrRange address_prefix prefix_len
  CelExpressionConfig
envoy.type.v3:
  FractionalPercent numerator denominator
  Percent value
  Int64Range start end
envoy.type.matcher.v3:
  StringMatcher exact prefix suffix safe_regex contains ignore_case
  RegexMatcher regex
  RegexMatchAndSubstitute pattern substitution
  PathMatcher path
  MetadataMatcher invert
  NodeMatcher
envoy.config.route.v3:
  RouteConfiguration name virtual_hosts
  VirtualHost name domains routes retry_policy typed_per_filter_config
  Route name match route non_forwarding_action typed_per_filter_config
  NonForwardingAction
  FilterConfig config is_optional disabled
  RouteMatch prefix path safe_regex case_sensitive runtime_fraction headers query_parameters
  QueryParameterMatcher name
  RouteAction cluster cluster_header weighted_clusters cluster_specifier_plugin max_stream_duration retry_policy hash_policy auto_host_rewrite
  RouteAction.MaxStreamDuration max_stream_duration grpc_timeout_header_max
  RouteAction.HashPolicy header filter_state terminal
  RouteAction.HashPolicy.Header header_name regex_rewrite
  RouteAction.HashPolicy.FilterState key
  WeightedCluster clusters total_weight
  WeightedCluster.ClusterWeight name weight typed_per_filter_config
  RetryPolicy retry_on num_retries retriable_status_codes retry_back_off
  RetryPolicy.RetryBackOff base_interval max_interval
  HeaderMatcher name exact_match safe_regex_match range_match present_match prefix_match suffix_match contains_match string_match invert_match
envoy.config.listener.v3:
  Listener name api_listener address filter_chains default_filter_chain filter_chain_matcher fcds_config use_original_dst listener_filters
  ApiListener api_listener
  ListenerFilter name
  Listener.FcdsConfig name
  FilterChain filter_chain_match filters transport_socket name
  FilterChainMatch destination_port prefix_ranges address_suffix suffix_len direct_source_prefix_ranges source_type source_prefix_ranges source_ports server_names transport_protocol application_protocols
  Filter name typed_config
envoy.config.rbac.v3:
  RBAC action policies audit_logging_options
  RBAC.AuditLoggingOptions audit_condition logger_configs
  RBAC.AuditLoggingOptions.AuditLoggerConfig audit_logger is_optional
  Policy permissions principals condition checked_condition cel_config
  Permission and_rules or_rules any header url_path destination_ip destination_port metadata not_rule requested_server_name
  Permission.Set rules
  Principal and_ids or_ids any authenticated source_ip direct_remote_ip remote_ip header url_path metadata not_id
  Principal.Set ids
  Principal.Authenticated principal_name
envoy.extensions.filters.http.rbac.v3:
  RBAC rules matcher
  RBACPerRoute rbac
envoy.extensions.filters.http.stateful_session.v3:
  StatefulSession session_state
  StatefulSessionPerRoute disabled stateful_session
envoy.extensions.http.stateful_session.cookie.v3:
  CookieBasedSessionState cookie
envoy.type.http.v3:
  Cookie name ttl path
envoy.extensions.rbac.audit_loggers.stream.v3:
  StdoutAuditLog
google.api.expr.v1alpha1:
  Expr
  CheckedExpr
xds.type.matcher.v3:
  Matcher
envoy.extensions.filters.network.http_connection_manager.v3:
  HttpConnectionManager rds route_config http_filters common_http_protocol_options xff_num_trusted_hops original_ip_detection_extensions
  Rds config_source route_config_name
  HttpFilter name typed_config is_optional
envoy.extensions.filters.http.router.v3:
  Router
envoy.extensions.filters.http.fault.v3:
  HTTPFault delay abort max_active_faults
  FaultAbort http_status grpc_status header_abort percentage
  FaultAbort.HeaderAbort
envoy.extensions.filters.common.fault.v3:
  FaultDelay fixed_delay header_delay percentage
  FaultDelay.HeaderDelay
envoy.config.cluster.v3:
  Cluster name type cluster_type eds_cluster_config lb_policy load_balancing_policy load_assignment circuit_breakers outlier_detection transport_socket transport_socket_matches lrs_server ring_hash_lb_config least_request_lb_config metadata lrs_report_endpoint_metrics common_lb_config
  Cluster.CommonLbConfig override_host_status
  Cluster.TransportSocketMatch name
  Cluster.CustomClusterType name typed_config
  Cluster.EdsClusterConfig eds_config service_name
  Cluster.RingHashLbConfig minimum_ring_size hash_function maximum_ring_size
  Cluster.LeastRequestLbConfig choice_count
  CircuitBreakers thresholds per_host_thresholds
  CircuitBreakers.Thresholds priority max_connections max_requests
  OutlierDetection interval base_ejection_time max_ejection_time max_ejection_percent success_rate_stdev_factor enforcing_success_rate success_rate_minimum_hosts success_rate_request_volume failure_percentage_threshold enforcing_failure_percentage failure_percentage_minimum_hosts failure_percentage_request_volume
  LoadBalancingPolicy policies
  LoadBalancingPolicy.Policy typed_extension_config
envoy.config.endpoint.v3:
  ClusterLoadAssignment cluster_name endpoints policy
  ClusterLoadAssignment.Policy drop_overloads
  ClusterLoadAssignment.Policy.DropOverload category drop_percentage
  LocalityLbEndpoints locality lb_endpoints load_balancing_weight priority
  LbEndpoint endpoint health_status load_balancing_weight metadata
  Endpoint address additional_addresses hostname
  Endpoint.AdditionalAddress address
  ClusterStats cluster_name cluster_service_name upstream_locality_stats total_dropped_requests dropped_requests load_report_interval
  ClusterStats.DroppedRequests category dropped_count
  UpstreamLocalityStats locality total_successful_requests total_requests_in_progress total_error_requests total_issued_requests cpu_utilization mem_utilization application_utilization load_metric_stats
  EndpointLoadMetricStats metric_name num_requests_finished_with_metric total_metric_value
  UnnamedEndpointLoadMetricStats num_requests_finished_with_metric total_metric_value
envoy.extensions.transport_sockets.tls.v3:
  DownstreamTlsContext common_tls_context require_client_certificate require_sni ocsp_staple_policy
  UpstreamTlsContext common_tls_context sni auto_host_sni auto_sni_san_validation
  CommonTlsContext tls_certificate_provider_instance tls_certificate_certificate_provider_instance tls_params tls_certificates tls_certificate_sds_secret_configs validation_context validation_context_sds_secret_config combined_validation_context validation_context_certificate_provider_instance custom_handshaker
  CommonTlsContext.CertificateProviderInstance instance_name certificate_name
  CommonTlsContext.CombinedCertificateValidationContext default_validation_context validation_context_certificate_provider_instance
  TlsParameters
  TlsCertificate
  SdsSecretConfig name
  CertificateProviderPluginInstance instance_name certificate_name
  CertificateValidationContext ca_certificate_provider_instance system_root_certs match_subject_alt_names match_typed_subject_alt_names verify_certificate_spki verify_certificate_hash require_signed_certificate_timestamp crl custom_validator_config
  CertificateValidationContext.SystemRootCerts
  SubjectAltNameMatcher san_type matcher
envoy.config.core.v3:
  DataSource
envoy.extensions.clusters.aggregate.v3:
  ClusterConfig clusters
envoy.extensions.load_balancing_policies.round_robin.v3:
  RoundRobin
envoy.extensions.load_balancing_policies.wrr_locality.v3:
  WrrLocality endpoint_picking_policy
envoy.extensions.load_balancing_policies.least_request.v3:
  LeastRequest choice_count
envoy.extensions.load_balancing_policies.ring_hash.v3:
  RingHash hash_function minimum_ring_size maximum_ring_size
envoy.extensions.load_balancing_policies.pick_first.v3:
  PickFirst shuffle_address_list
envoy.extensions.load_balancing_policies.client_side_weighted_round_robin.v3:
  ClientSideWeightedRoundRobin enable_oob_load_report oob_reporting_period blackout_period weight_expiration_period weight_update_period error_utilization_penalty metric_names_for_computing_utilization
xds.type.v3:
  TypedStruct *
udpa.type.v1:
  TypedStruct *
"""

TYPED_STRUCT = """syntax = "proto3";
package {package};
import "google/protobuf/struct.proto";
message TypedStruct {{
  string type_url = 1;
  google.protobuf.Struct value = 2;
}}
"""


def parse_keep():
    keep, prefix = {}, ""
    for line in KEEP.splitlines():
        words = line.split()
        if not words:
            continue
        if line[0] != " ":
            prefix = words[0].rstrip(":")
        else:
            keep[f"{prefix}.{words[0]}"] = set(words[1:])
    return keep


class Trim:
    def __init__(self, keep):
        self.keep = keep
        self.used = set()
        self.enums = set()
        self.files = {}

    def message(self, src, full):
        fields = self.keep[full]
        self.used.add(full)
        out = d.DescriptorProto(name=src.name)
        oneofs = {}
        seen = set()
        for f in src.field:
            if "*" not in fields and f.name not in fields:
                continue
            seen.add(f.name)
            g = out.field.add()
            g.CopyFrom(f)
            g.ClearField("options")
            if f.options.HasField("packed"):
                g.options.packed = f.options.packed
            if f.HasField("oneof_index"):
                if f.oneof_index not in oneofs:
                    oneofs[f.oneof_index] = len(out.oneof_decl)
                    out.oneof_decl.add(name=src.oneof_decl[f.oneof_index].name)
                g.oneof_index = oneofs[f.oneof_index]
            if f.type == f.TYPE_ENUM:
                self.enums.add(f.type_name[1:])
            elif f.type == f.TYPE_MESSAGE:
                target = f.type_name[1:]
                entry = [n for n in src.nested_type if f"{full}.{n.name}" == target]
                if entry and entry[0].options.map_entry:
                    m = out.nested_type.add()
                    m.CopyFrom(entry[0])
                elif target not in self.keep and not target.startswith(
                    ("google.protobuf.", "google.rpc.")
                ):
                    sys.exit(f"{full}.{f.name}: {target} is not in KEEP")
        missing = fields - seen - {"*"}
        if missing:
            sys.exit(f"{full}: no such field {sorted(missing)}")
        for n in src.nested_type:
            if f"{full}.{n.name}" in self.keep:
                out.nested_type.append(self.message(n, f"{full}.{n.name}"))
        return out

    def file(self, src):
        pkg = src.package
        out = self.files.setdefault(
            pkg,
            d.FileDescriptorProto(
                name=pkg.replace(".", "_") + ".proto", package=pkg, syntax="proto3"
            ),
        )
        for m in src.message_type:
            if f"{pkg}.{m.name}" in self.keep:
                out.message_type.append(self.message(m, f"{pkg}.{m.name}"))
        for s in src.service:
            methods = self.keep.get(f"{pkg}.{s.name}")
            if methods is None:
                continue
            self.used.add(f"{pkg}.{s.name}")
            t = out.service.add(name=s.name)
            for m in s.method:
                if m.name in methods:
                    n = t.method.add()
                    n.CopyFrom(m)
                    n.ClearField("options")

    def add_enums(self, files):
        def nested(src, out, full):
            for e in src.enum_type:
                if f"{full}.{e.name}" in self.enums:
                    self.enum(e, out.enum_type.add())
            for n in src.nested_type:
                for o in out.nested_type:
                    if o.name == n.name:
                        nested(n, o, f"{full}.{n.name}")

        for src in files:
            out = self.files.get(src.package)
            if out is None:
                continue
            for e in src.enum_type:
                if f"{src.package}.{e.name}" in self.enums:
                    self.enum(e, out.enum_type.add())
            for m in src.message_type:
                for o in out.message_type:
                    if o.name == m.name:
                        nested(m, o, f"{src.package}.{m.name}")

    @staticmethod
    def enum(src, out):
        out.name = src.name
        for v in src.value:
            out.value.add(name=v.name, number=v.number)

    def link(self, owner):
        """Fill in imports now that every type has its new home."""
        def refs(m):
            for f in m.field:
                if f.type_name:
                    yield f.type_name[1:]
            for n in m.nested_type:
                yield from refs(n)

        for out in self.files.values():
            deps = set()
            names = [r for m in out.message_type for r in refs(m)]
            for s in out.service:
                for m in s.method:
                    names += [m.input_type[1:], m.output_type[1:]]
            for r in names:
                deps.add(owner(r))
            deps.discard(out.name)
            out.dependency.extend(sorted(deps))


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--root", action="append", required=True)
    ap.add_argument("--out", default=str(pathlib.Path(__file__).resolve().parent.parent
                                        / "pbrs-grpc/proto/xds/client.fds"))
    args = ap.parse_args()
    import grpc_tools

    wkt = pathlib.Path(grpc_tools.__file__).parent / "_proto"
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        for path in SOURCES:
            if path.endswith("typed_struct.proto") and not any(
                (pathlib.Path(r) / path).exists() for r in args.root
            ):
                (tmp / path).parent.mkdir(parents=True, exist_ok=True)
                package = path.rsplit("/", 1)[0].replace("/", ".")
                (tmp / path).write_text(TYPED_STRUCT.format(package=package))
        full = tmp / "full.fds"
        subprocess.run(
            [sys.executable, "-m", "grpc_tools.protoc", "--include_imports", "-o", str(full)]
            + [f"-I{r}" for r in [*args.root, str(tmp), str(wkt)]] + SOURCES,
            check=True,
        )
        fds = d.FileDescriptorSet.FromString(full.read_bytes())

    trim = Trim(parse_keep())
    google = {}
    for f in fds.file:
        if f.package in ("google.protobuf", "google.rpc"):
            for m in f.message_type:
                google[f"{f.package}.{m.name}"] = f
        else:
            trim.file(f)
    if unused := set(trim.keep) - trim.used:
        sys.exit(f"not found: {sorted(unused)}")
    trim.files = {p: f for p, f in trim.files.items() if f.message_type}
    trim.add_enums(fds.file)

    def owner(name):
        if name in google:
            return google[name].name
        return max(
            (f for p, f in trim.files.items() if name.startswith(p + ".")),
            key=lambda f: len(f.package),
        ).name

    trim.link(owner)
    out, done = d.FileDescriptorSet(), set()
    by_name = {f.name: f for f in trim.files.values()}
    by_name.update({f.name: f for f in google.values()})

    def emit(name):
        if name in done:
            return
        done.add(name)
        for dep in by_name[name].dependency:
            emit(dep)
        f = out.file.add()
        f.CopyFrom(by_name[name])
        f.ClearField("source_code_info")

    for f in sorted(trim.files.values(), key=lambda f: f.name):
        emit(f.name)
    pathlib.Path(args.out).write_bytes(out.SerializeToString(deterministic=True))
    for f in out.file:
        print(f"{f.name}: {len(f.message_type)} messages")


if __name__ == "__main__":
    main()
