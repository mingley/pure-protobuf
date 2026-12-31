//! Generated messages for the trimmed Envoy v3 API (`scripts/gen-xds-fds.py`).
#![allow(
    missing_docs,
    dead_code,
    unreachable_pub,
    unused_imports,
    clippy::all,
    clippy::restriction,
    clippy::pedantic,
    reason = "messages come from the code generator"
)]

pub mod envoy {
    pub mod admin {
        pub mod v3 {
            include!(concat!(env!("OUT_DIR"), "/envoy_admin_v3.rs"));
        }
    }
    pub mod config {
        pub mod cluster {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_config_cluster_v3.rs"));
            }
        }
        pub mod core {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_config_core_v3.rs"));
            }
        }
        pub mod endpoint {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_config_endpoint_v3.rs"));
            }
        }
        pub mod listener {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_config_listener_v3.rs"));
            }
        }
        pub mod rbac {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_config_rbac_v3.rs"));
            }
        }
        pub mod route {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_config_route_v3.rs"));
            }
        }
    }
    pub mod extensions {
        pub mod clusters {
            pub mod aggregate {
                pub mod v3 {
                    include!(concat!(
                        env!("OUT_DIR"),
                        "/envoy_extensions_clusters_aggregate_v3.rs"
                    ));
                }
            }
        }
        pub mod filters {
            pub mod common {
                pub mod fault {
                    pub mod v3 {
                        include!(concat!(
                            env!("OUT_DIR"),
                            "/envoy_extensions_filters_common_fault_v3.rs"
                        ));
                    }
                }
            }
            pub mod http {
                pub mod fault {
                    pub mod v3 {
                        include!(concat!(
                            env!("OUT_DIR"),
                            "/envoy_extensions_filters_http_fault_v3.rs"
                        ));
                    }
                }
                pub mod rbac {
                    pub mod v3 {
                        include!(concat!(
                            env!("OUT_DIR"),
                            "/envoy_extensions_filters_http_rbac_v3.rs"
                        ));
                    }
                }
                pub mod stateful_session {
                    pub mod v3 {
                        include!(concat!(
                            env!("OUT_DIR"),
                            "/envoy_extensions_filters_http_stateful_session_v3.rs"
                        ));
                    }
                }
                pub mod router {
                    pub mod v3 {
                        include!(concat!(
                            env!("OUT_DIR"),
                            "/envoy_extensions_filters_http_router_v3.rs"
                        ));
                    }
                }
            }
            pub mod network {
                pub mod http_connection_manager {
                    pub mod v3 {
                        include!(concat!(
                            env!("OUT_DIR"),
                            "/envoy_extensions_filters_network_http_connection_manager_v3.rs"
                        ));
                    }
                }
            }
        }
        pub mod http {
            pub mod stateful_session {
                pub mod cookie {
                    pub mod v3 {
                        include!(concat!(
                            env!("OUT_DIR"),
                            "/envoy_extensions_http_stateful_session_cookie_v3.rs"
                        ));
                    }
                }
            }
        }
        pub mod load_balancing_policies {
            pub mod client_side_weighted_round_robin {
                pub mod v3 {
                    include!(concat!(
                        env!("OUT_DIR"),
                        "/envoy_extensions_load_balancing_policies_client_side_weighted_round_robin_v3.rs"
                    ));
                }
            }
            pub mod least_request {
                pub mod v3 {
                    include!(concat!(
                        env!("OUT_DIR"),
                        "/envoy_extensions_load_balancing_policies_least_request_v3.rs"
                    ));
                }
            }
            pub mod pick_first {
                pub mod v3 {
                    include!(concat!(
                        env!("OUT_DIR"),
                        "/envoy_extensions_load_balancing_policies_pick_first_v3.rs"
                    ));
                }
            }
            pub mod ring_hash {
                pub mod v3 {
                    include!(concat!(
                        env!("OUT_DIR"),
                        "/envoy_extensions_load_balancing_policies_ring_hash_v3.rs"
                    ));
                }
            }
            pub mod round_robin {
                pub mod v3 {
                    include!(concat!(
                        env!("OUT_DIR"),
                        "/envoy_extensions_load_balancing_policies_round_robin_v3.rs"
                    ));
                }
            }
            pub mod wrr_locality {
                pub mod v3 {
                    include!(concat!(
                        env!("OUT_DIR"),
                        "/envoy_extensions_load_balancing_policies_wrr_locality_v3.rs"
                    ));
                }
            }
        }
        pub mod rbac {
            pub mod audit_loggers {
                pub mod stream {
                    pub mod v3 {
                        include!(concat!(
                            env!("OUT_DIR"),
                            "/envoy_extensions_rbac_audit_loggers_stream_v3.rs"
                        ));
                    }
                }
            }
        }
        pub mod transport_sockets {
            pub mod tls {
                pub mod v3 {
                    include!(concat!(
                        env!("OUT_DIR"),
                        "/envoy_extensions_transport_sockets_tls_v3.rs"
                    ));
                }
            }
        }
    }
    pub mod service {
        pub mod discovery {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_service_discovery_v3.rs"));
            }
        }
        pub mod load_stats {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_service_load_stats_v3.rs"));
            }
        }
        pub mod status {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_service_status_v3.rs"));
            }
        }
    }
    pub mod r#type {
        pub mod http {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_type_http_v3.rs"));
            }
        }
        pub mod matcher {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/envoy_type_matcher_v3.rs"));
            }
        }
        pub mod v3 {
            include!(concat!(env!("OUT_DIR"), "/envoy_type_v3.rs"));
        }
    }
}
pub mod google {
    pub mod api {
        pub mod expr {
            pub mod v1alpha1 {
                include!(concat!(env!("OUT_DIR"), "/google_api_expr_v1alpha1.rs"));
            }
        }
    }
}
pub mod udpa {
    pub mod r#type {
        pub mod v1 {
            include!(concat!(env!("OUT_DIR"), "/udpa_type_v1.rs"));
        }
    }
}
pub mod xds {
    pub mod r#type {
        pub mod matcher {
            pub mod v3 {
                include!(concat!(env!("OUT_DIR"), "/xds_type_matcher_v3.rs"));
            }
        }
        pub mod v3 {
            include!(concat!(env!("OUT_DIR"), "/xds_type_v3.rs"));
        }
    }
}
