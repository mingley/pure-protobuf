//! Service-config glue: method lookup, throttling, and per-call wire settings.

use super::pool::HealthDirective;
use crate::config::Wire;
use crate::service_config::MethodConfig;

impl super::Channel {
    /// The method entry covering `path`, if a document is attached and covers it.
    #[cfg(feature = "tonic")]
    pub(crate) fn method_config_for(&self, path: &str) -> Option<MethodConfig> {
        let state = self.local.service_config.get()?;
        let (service, method) = crate::telemetry::split_path(path);
        state.config.method_config(service, method).cloned()
    }

    /// Method entry from a state the caller already loaded.
    ///
    /// `prepare_outbound` and `wire_for` both need it. Loading the document
    /// twice takes the service-config lock twice on every call.
    pub(crate) fn method_entry<'a>(
        state: Option<&'a crate::service_config::ServiceConfigState>,
        path: &str,
    ) -> Option<&'a MethodConfig> {
        let state = state?;
        let (service, method) = crate::telemetry::split_path(path);
        state.config.method_config(service, method)
    }

    /// Client-side health checking for LB subchannels (A17): the
    /// watched service name when the master switch is on and the
    /// attached document opts in with `healthCheckConfig`. Resolved
    /// per acquire so live adoption and per-clone documents apply;
    /// subchannels snapshot it at dial.
    pub(crate) fn health_directive(&self) -> Option<HealthDirective> {
        if !self.local.config.health_checking_enabled() {
            return None;
        }
        self.health_directive_enabled()
    }

    /// Health checking is enabled. The document read and service-name copy
    /// stay out of the disabled path, which is one config-byte check.
    #[cold]
    #[inline(never)]
    fn health_directive_enabled(&self) -> Option<HealthDirective> {
        let state = self.local.service_config.get()?;
        if !state.config.health_check_config() {
            return None;
        }
        Some(HealthDirective {
            service: state
                .config
                .health_service_name()
                .unwrap_or_default()
                .to_owned(),
        })
    }

    /// Request hash for ring_hash picks (A76): the configured header's
    /// value hashed, a random hash when the header is configured but
    /// absent, or `None` when this channel runs another policy or the
    /// policy has no hash source (picks fail then). Resolved per
    /// acquire from the call's metadata.
    pub(crate) fn ring_request_hash(&self, md: &crate::metadata::Metadata) -> Option<u64> {
        let super::pool::Endpoint::Resolved { lb: Some(lb), .. } = &self.inner.endpoint else {
            return None;
        };
        lb.request_hash(md)
    }

    #[cfg(feature = "tonic")]
    pub(crate) fn ring_request_hash_headers(&self, headers: &http::HeaderMap) -> Option<u64> {
        let super::pool::Endpoint::Resolved { lb: Some(lb), .. } = &self.inner.endpoint else {
            return None;
        };
        if !lb.uses_request_hash() {
            return None;
        }
        let md = crate::metadata::Metadata::from_headers(headers);
        lb.request_hash(&md)
    }

    /// Record a finished hedged unary call in the throttling bucket, if configured.
    ///
    /// Success refunds `tokenRatio`; any failure (including cancellation and
    /// deadline) removes one token. Local rejections that never ran (a
    /// refused interceptor, an unencodable message, a full concurrency
    /// semaphore) are not call outcomes and are not recorded.
    pub(crate) async fn note_call_outcome(&self, ok: bool) {
        if let Some(state) = self.local.service_config.get() {
            if let Some(throttler) = &state.throttler {
                if ok {
                    throttler.on_success().await;
                } else {
                    throttler.on_failure().await;
                }
            }
        }
    }

    /// Whether the throttling bucket allows another retry or hedged send.
    ///
    /// `true` when no `retryThrottling` is configured.
    pub(crate) async fn retry_allowed(&self) -> bool {
        let state = self.local.service_config.get();
        match state.as_ref().and_then(|state| state.throttler.as_ref()) {
            Some(throttler) => throttler.retry_allowed().await,
            None => true,
        }
    }

    /// Per-call wire settings: channel settings tightened by the method entry.
    ///
    /// `maxRequestMessageBytes` tightens the encoding cap and
    /// `maxResponseMessageBytes` tightens the decoding cap; a method entry
    /// never loosens an explicit channel cap.
    pub(crate) fn wire_for(
        &self,
        path: &str,
        state: Option<&crate::service_config::ServiceConfigState>,
    ) -> Wire {
        let mut wire = self.local.config.wire();
        // No document: the channel wire is already final. Method tightening
        // builds a path split and a config walk that this call never uses.
        if state.is_some() {
            Self::tighten_wire_for_method(&mut wire, path, state);
        }
        wire
    }

    #[inline(never)]
    fn tighten_wire_for_method(
        wire: &mut Wire,
        path: &str,
        state: Option<&crate::service_config::ServiceConfigState>,
    ) {
        if let Some(method) = Self::method_entry(state, path) {
            if let Some(max) = method.max_request_message_bytes {
                let tight = wire.limits.max_encoding().map_or(max, |base| base.min(max));
                wire.limits = wire.limits.with_max_encoding(tight);
            }
            if let Some(max) = method.max_response_message_bytes {
                let tight = wire.limits.max_decoding().map_or(max, |base| base.min(max));
                wire.limits = wire.limits.with_max_decoding(tight);
            }
        }
    }
}
