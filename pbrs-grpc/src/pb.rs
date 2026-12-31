//! Attach structured information to a gRPC error.
//!
//! Build [`ErrorDetails`] and pass it to [`crate::Status::from_error_details`].
//! On the client, [`crate::Status::error_details`] reads the standard messages
//! and preserves extra [`Any`] payloads.
//!
//! ```
//! use pbrs_grpc::{Code, Status};
//! use pbrs_grpc::pb::{BadRequest, ErrorDetails, ErrorInfo};
//!
//! let details = ErrorDetails::new()
//!     .with_error_info(ErrorInfo::with_reason("INVALID_ORDER", "orders.example.com"))
//!     .with_bad_request(BadRequest::with_field("quantity", "must be positive")
//!         .with_field_entry("product_id", "required"));
//! let status = Status::from_error_details(Code::InvalidArgument, "invalid order", &details)?;
//! let bad = status.bad_request().expect("field violations");
//! assert_eq!(bad.field_violations().len(), 2);
//! # Ok::<(), Status>(())
//! ```
//!
//! [`Status`] in this module is the generated `google.rpc.Status` carried
//! by `grpc-status-details-bin`. [`crate::Status`] represents the RPC outcome.
//! Use [`Any::pack`] and [`Any::unpack`] for custom messages.

#![allow(missing_docs, reason = "messages come from the code generator")]

pub(crate) mod status_pb {
    include!(concat!(env!("OUT_DIR"), "/status.rs"));
}

mod details_pb {
    include!(concat!(env!("OUT_DIR"), "/error_details.rs"));
}

/// [`bad_request::FieldViolation`], also available at this module root.
pub use details_pb::FieldViolation;
/// [`help::Link`], also available at this module root.
pub use details_pb::Link;
/// [`BadRequest`] nested types (`FieldViolation`).
pub use details_pb::bad_request;
/// [`Help`] nested types (`Link`).
pub use details_pb::help;
/// [`PreconditionFailure`] nested types (`Violation`).
pub use details_pb::precondition_failure;
/// [`QuotaFailure`] nested types (`Violation`).
pub use details_pb::quota_failure;
pub use details_pb::{
    BadRequest, DebugInfo, Duration, ErrorInfo, Help, LocalizedMessage, PreconditionFailure,
    QuotaFailure, RequestInfo, ResourceInfo, RetryInfo,
};
pub use status_pb::{Any, Status};

/// Prefix used by [`Any::pack`]. The type name after the last `/` is what
/// [`Any::is`] and [`Any::unpack`] compare against, so a different prefix
/// still unpacks.
pub const TYPE_URL_PREFIX: &str = "type.googleapis.com/";

fn type_name_of(type_url: &str) -> &str {
    type_url.rsplit('/').next().unwrap_or(type_url)
}

fn type_url_str(any: &Any) -> &str {
    any.type_url().to_str().unwrap_or("")
}

impl Any {
    /// Pack `msg` as `type.googleapis.com/<FULL_NAME>`.
    ///
    /// ```
    /// use pbrs_grpc::pb::{Any, ErrorInfo};
    ///
    /// let info = ErrorInfo::with_reason("API_DISABLED", "example.com");
    /// let any = Any::pack(&info)?;
    /// assert!(any.is::<ErrorInfo>());
    /// let got = any.unpack::<ErrorInfo>()?;
    /// assert_eq!(got.reason().to_str().unwrap_or(""), "API_DISABLED");
    /// # Ok::<(), pbrs_grpc::Status>(())
    /// ```
    pub fn pack<M: pbrs::Serialize + pbrs::MessageName>(msg: &M) -> Result<Self, crate::Status> {
        Self::pack_with(format!("{TYPE_URL_PREFIX}{}", M::FULL_NAME), msg)
    }

    /// Pack `msg` with an explicit type URL.
    ///
    /// Use this when talking to a peer that does not use the
    /// `type.googleapis.com/` prefix. [`Self::unpack`] still matches on the
    /// type name after the last `/`.
    ///
    /// ```
    /// use pbrs_grpc::pb::{Any, ErrorInfo};
    ///
    /// let info = ErrorInfo::with_reason("API_DISABLED", "example.com");
    /// let any = Any::pack_with("example.com/google.rpc.ErrorInfo", &info)?;
    /// assert!(any.is::<ErrorInfo>());
    /// let got = any.unpack::<ErrorInfo>()?;
    /// assert_eq!(got.reason().to_str().unwrap_or(""), "API_DISABLED");
    /// # Ok::<(), pbrs_grpc::Status>(())
    /// ```
    pub fn pack_with<M: pbrs::Serialize>(
        type_url: impl Into<String>,
        msg: &M,
    ) -> Result<Self, crate::Status> {
        let bytes = msg
            .serialize()
            .map_err(|e| crate::Status::internal(format!("serialize: {e}")))?;
        let mut any = Self::new();
        any.set_type_url(type_url.into());
        any.set_value(bytes);
        Ok(any)
    }

    /// Whether this `Any` names `M`.
    ///
    /// Compares the protobuf full name, so
    /// `type.googleapis.com/google.rpc.ErrorInfo` and
    /// `example.com/google.rpc.ErrorInfo` both match [`ErrorInfo`].
    ///
    /// ```
    /// use pbrs_grpc::pb::{Any, ErrorInfo, RetryInfo};
    ///
    /// let info = ErrorInfo::with_reason("TYPE_CHECK", "types.example.com");
    /// let any = Any::pack_with("example.org/google.rpc.ErrorInfo", &info)?;
    /// assert!(any.is::<ErrorInfo>());
    /// assert!(!any.is::<RetryInfo>());
    /// # Ok::<(), pbrs_grpc::Status>(())
    /// ```
    #[must_use]
    pub fn is<M: pbrs::MessageName>(&self) -> bool {
        type_name_of(type_url_str(self)) == M::FULL_NAME
    }

    /// Decode the payload as `M`, after checking the type URL.
    ///
    /// [`crate::Code::InvalidArgument`] if the type URL names a different
    /// message; [`crate::Code::Internal`] if the bytes are not a valid `M`.
    ///
    /// ```
    /// use pbrs_grpc::pb::{Any, ErrorInfo, RetryInfo};
    /// use pbrs_grpc::Code;
    ///
    /// let info = ErrorInfo::with_reason("WRONG_TYPE", "unpack.example.com");
    /// let any = Any::pack(&info)?;
    /// let err = any.unpack::<RetryInfo>().expect_err("type");
    /// assert_eq!(err.code(), Code::InvalidArgument);
    /// # Ok::<(), pbrs_grpc::Status>(())
    /// ```
    ///
    /// ```
    /// use pbrs_grpc::pb::{Any, ErrorInfo};
    /// use pbrs_grpc::Code;
    ///
    /// let mut any = Any::pack(&ErrorInfo::with_reason("BAD_BYTES", "corrupt.example.com"))?;
    /// assert!(any.is::<ErrorInfo>());
    /// any.set_value(vec![0xff]);
    /// let err = any.unpack::<ErrorInfo>().expect_err("bytes");
    /// assert_eq!(err.code(), Code::Internal);
    /// # Ok::<(), pbrs_grpc::Status>(())
    /// ```
    pub fn unpack<M: pbrs::Parse + Default + pbrs::MessageName>(&self) -> Result<M, crate::Status> {
        if !self.is::<M>() {
            return Err(crate::Status::invalid_argument(format!(
                "Any type {} is not {}",
                type_url_str(self),
                M::FULL_NAME
            )));
        }
        self.unpack_payload()
    }

    // The caller has matched the full name in the type URL.
    fn unpack_payload<M: pbrs::Parse + pbrs::MessageName>(&self) -> Result<M, crate::Status> {
        M::parse(self.value()).map_err(|_| {
            crate::Status::internal(format!("Any payload is not a valid {}", M::FULL_NAME))
        })
    }
}

impl Duration {
    /// `google.protobuf.Duration` for a non-negative `std` duration.
    ///
    /// Seconds saturate at [`i64::MAX`]. Nanos always fit the protobuf range.
    ///
    /// ```
    /// use pbrs_grpc::pb::Duration;
    ///
    /// let proto = Duration::from_std(std::time::Duration::from_secs(7));
    /// assert_eq!(
    ///     proto.try_to_std()?,
    ///     std::time::Duration::from_secs(7)
    /// );
    /// # Ok::<(), pbrs_grpc::Status>(())
    /// ```
    ///
    /// ```
    /// use pbrs_grpc::pb::Duration;
    ///
    /// let proto = Duration::from_std(std::time::Duration::from_secs(u64::MAX));
    /// assert_eq!(proto.seconds(), i64::MAX);
    /// ```
    #[must_use]
    pub fn from_std(delay: std::time::Duration) -> Self {
        let mut out = Self::new();
        out.set_seconds(i64::try_from(delay.as_secs()).unwrap_or(i64::MAX));
        out.set_nanos(i32::try_from(delay.subsec_nanos()).unwrap_or(0));
        out
    }

    /// Convert to [`std::time::Duration`].
    ///
    /// Negative seconds or nanos, or nanos ≥ 1s, are
    /// [`crate::Code::InvalidArgument`]. An overflow of `std`'s range is the
    /// same code rather than a panic.
    ///
    /// ```
    /// use pbrs_grpc::pb::Duration;
    /// use pbrs_grpc::Code;
    ///
    /// let mut proto = Duration::new();
    /// proto.set_seconds(-1);
    /// let err = proto.try_to_std().expect_err("negative");
    /// assert_eq!(err.code(), Code::InvalidArgument);
    /// ```
    ///
    /// ```
    /// use pbrs_grpc::pb::Duration;
    /// use pbrs_grpc::Code;
    ///
    /// let mut proto = Duration::new();
    /// proto.set_nanos(1_000_000_000);
    /// let err = proto.try_to_std().expect_err("nanos");
    /// assert_eq!(err.code(), Code::InvalidArgument);
    /// ```
    ///
    /// ```
    /// use pbrs_grpc::pb::Duration;
    /// use pbrs_grpc::Code;
    ///
    /// let mut proto = Duration::new();
    /// proto.set_nanos(-1);
    /// let err = proto.try_to_std().expect_err("neg-nanos");
    /// assert_eq!(err.code(), Code::InvalidArgument);
    /// ```
    pub fn try_to_std(&self) -> Result<std::time::Duration, crate::Status> {
        let seconds = self.seconds();
        let nanos = self.nanos();
        if seconds < 0 || nanos < 0 {
            return Err(crate::Status::invalid_argument(
                "google.protobuf.Duration is negative",
            ));
        }
        let nanos = u32::try_from(nanos).unwrap_or(0);
        if nanos >= 1_000_000_000 {
            return Err(crate::Status::invalid_argument(
                "google.protobuf.Duration nanos out of range",
            ));
        }
        let seconds = u64::try_from(seconds).unwrap_or(u64::MAX);
        std::time::Duration::from_secs(seconds)
            .checked_add(std::time::Duration::from_nanos(u64::from(nanos)))
            .ok_or_else(|| {
                crate::Status::invalid_argument("google.protobuf.Duration overflows Duration")
            })
    }
}

impl ErrorInfo {
    /// Identify an error by its machine-readable reason and domain.
    #[must_use]
    pub fn with_reason(reason: impl Into<String>, domain: impl Into<String>) -> Self {
        let mut info = Self::new();
        info.set_reason(reason.into());
        info.set_domain(domain.into());
        info
    }

    /// Set a metadata entry, replacing any previous value for this key.
    #[must_use]
    pub fn with_metadata(mut self, key: impl AsRef<str>, value: impl AsRef<str>) -> Self {
        self.metadata_mut().insert(key.as_ref(), value.as_ref());
        self
    }
}

impl RetryInfo {
    /// Suggest how long to wait before retrying. [`Duration::from_std`] converts the delay.
    #[must_use]
    pub fn with_retry_delay(delay: std::time::Duration) -> Self {
        let mut info = Self::new();
        info.set_retry_delay(Duration::from_std(delay));
        info
    }
}

impl FieldViolation {
    /// Describe a violation at a request field path.
    #[must_use]
    pub fn with_field(field: impl Into<String>, description: impl Into<String>) -> Self {
        let mut violation = Self::new();
        violation.set_field(field.into());
        violation.set_description(description.into());
        violation
    }

    /// Set the machine-readable reason for this violation.
    #[must_use]
    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.set_reason(reason.into());
        self
    }

    /// Add a user-facing explanation in the selected locale.
    #[must_use]
    pub fn with_localized_message(mut self, localized_message: LocalizedMessage) -> Self {
        self.set_localized_message(localized_message);
        self
    }
}

impl BadRequest {
    /// Start a list of field violations with one path and explanation.
    #[must_use]
    pub fn with_field(field: impl Into<String>, description: impl Into<String>) -> Self {
        let mut bad = Self::new();
        bad.set_field_violations([FieldViolation::with_field(field, description)]);
        bad
    }

    /// Append another field violation in report order.
    #[must_use]
    pub fn with_field_entry(
        mut self,
        field: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        self.field_violations_mut()
            .push(FieldViolation::with_field(field, description));
        self
    }
}

impl quota_failure::Violation {
    /// Describe a quota violation for a particular subject.
    #[must_use]
    pub fn with_subject(subject: impl Into<String>, description: impl Into<String>) -> Self {
        let mut violation = Self::new();
        violation.set_subject(subject.into());
        violation.set_description(description.into());
        violation
    }

    /// Name the API service that enforces this quota.
    #[must_use]
    pub fn with_api_service(mut self, api_service: impl Into<String>) -> Self {
        self.set_api_service(api_service.into());
        self
    }

    /// Name the metric used to measure consumption.
    #[must_use]
    pub fn with_quota_metric(mut self, quota_metric: impl Into<String>) -> Self {
        self.set_quota_metric(quota_metric.into());
        self
    }

    /// Identify the limit on that metric.
    #[must_use]
    pub fn with_quota_id(mut self, quota_id: impl Into<String>) -> Self {
        self.set_quota_id(quota_id.into());
        self
    }

    /// Set one quota dimension, replacing any previous value for this key.
    #[must_use]
    pub fn with_quota_dimension(mut self, key: impl AsRef<str>, value: impl AsRef<str>) -> Self {
        self.quota_dimensions_mut()
            .insert(key.as_ref(), value.as_ref());
        self
    }

    /// Set the current quota limit.
    #[must_use]
    pub fn with_quota_value(mut self, quota_value: i64) -> Self {
        self.set_quota_value(quota_value);
        self
    }

    /// Set the limit that will apply after a pending quota change.
    #[must_use]
    pub fn with_future_quota_value(mut self, future_quota_value: i64) -> Self {
        self.set_future_quota_value(future_quota_value);
        self
    }
}

impl QuotaFailure {
    /// Start a quota failure with one subject and explanation.
    #[must_use]
    pub fn with_violation(subject: impl Into<String>, description: impl Into<String>) -> Self {
        let mut quota = Self::new();
        quota.set_violations([quota_failure::Violation::with_subject(subject, description)]);
        quota
    }

    /// Append another quota violation.
    #[must_use]
    pub fn with_violation_entry(
        mut self,
        subject: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        self.violations_mut()
            .push(quota_failure::Violation::with_subject(subject, description));
        self
    }
}

impl precondition_failure::Violation {
    /// Identify a failed condition, its subject and the reason it failed.
    #[must_use]
    pub fn with_type(
        r#type: impl Into<String>,
        subject: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        let mut violation = Self::new();
        violation.set_type(r#type.into());
        violation.set_subject(subject.into());
        violation.set_description(description.into());
        violation
    }
}

impl PreconditionFailure {
    /// Start a precondition failure with one violation.
    #[must_use]
    pub fn with_violation(
        r#type: impl Into<String>,
        subject: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        let mut pre = Self::new();
        pre.set_violations([precondition_failure::Violation::with_type(
            r#type,
            subject,
            description,
        )]);
        pre
    }

    /// Append another failed precondition.
    #[must_use]
    pub fn with_violation_entry(
        mut self,
        r#type: impl Into<String>,
        subject: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        self.violations_mut()
            .push(precondition_failure::Violation::with_type(
                r#type,
                subject,
                description,
            ));
        self
    }
}

impl help::Link {
    /// Label a URL where the caller can find more information.
    #[must_use]
    pub fn with_url(description: impl Into<String>, url: impl Into<String>) -> Self {
        let mut link = Self::new();
        link.set_description(description.into());
        link.set_url(url.into());
        link
    }
}

impl Help {
    /// Start a help message with one labeled URL.
    #[must_use]
    pub fn with_link(description: impl Into<String>, url: impl Into<String>) -> Self {
        let link = help::Link::with_url(description, url);
        let mut out = Self::new();
        out.set_links([link]);
        out
    }

    /// Append another labeled URL.
    #[must_use]
    pub fn with_link_entry(
        mut self,
        description: impl Into<String>,
        url: impl Into<String>,
    ) -> Self {
        self.links_mut()
            .push(help::Link::with_url(description, url));
        self
    }
}

impl LocalizedMessage {
    /// Pair a user-facing message with its locale.
    #[must_use]
    pub fn with_locale(locale: impl Into<String>, message: impl Into<String>) -> Self {
        let mut local = Self::new();
        local.set_locale(locale.into());
        local.set_message(message.into());
        local
    }
}

impl RequestInfo {
    /// Attach a request ID and service-specific diagnostic data.
    #[must_use]
    pub fn with_request_id(request_id: impl Into<String>, serving_data: impl Into<String>) -> Self {
        let mut info = Self::new();
        info.set_request_id(request_id.into());
        info.set_serving_data(serving_data.into());
        info
    }
}

impl ResourceInfo {
    /// Identify the affected resource by type, name and owner.
    #[must_use]
    pub fn with_resource(
        resource_type: impl Into<String>,
        resource_name: impl Into<String>,
        owner: impl Into<String>,
    ) -> Self {
        let mut info = Self::new();
        info.set_resource_type(resource_type.into());
        info.set_resource_name(resource_name.into());
        info.set_owner(owner.into());
        info
    }

    /// Describe how the resource relates to the failure.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.set_description(description.into());
        self
    }
}

impl DebugInfo {
    /// Start a stack trace with one entry and a diagnostic message.
    #[must_use]
    pub fn with_stack(entry: impl Into<String>, detail: impl Into<String>) -> Self {
        let mut info = Self::new();
        info.stack_entries_mut().push(entry.into());
        info.set_detail(detail.into());
        info
    }

    /// Append another stack entry.
    #[must_use]
    pub fn with_stack_entry(mut self, entry: impl Into<String>) -> Self {
        self.stack_entries_mut().push(entry.into());
        self
    }
}

impl Status {
    /// Build a `google.rpc.Status` with the supplied [`Any`] messages in order.
    pub fn with_details(
        code: crate::Code,
        message: impl Into<String>,
        details: impl IntoIterator<Item = Any>,
    ) -> Self {
        let mut rpc = Self::new();
        rpc.set_code(code.to_i32());
        rpc.set_message(message.into());
        rpc.set_details(details);
        rpc
    }
}

/// Standard details from a [`crate::Status`] and any additional [`Any`] payloads.
///
/// Each standard type has one slot. Use [`Self::from_rpc`] to decode the
/// generated status and [`Self::to_anys`] to pack a new detail list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ErrorDetails {
    /// [`ErrorInfo`].
    pub error_info: Option<ErrorInfo>,
    /// [`RetryInfo`].
    pub retry_info: Option<RetryInfo>,
    /// [`DebugInfo`].
    pub debug_info: Option<DebugInfo>,
    /// [`QuotaFailure`].
    pub quota_failure: Option<QuotaFailure>,
    /// [`PreconditionFailure`].
    pub precondition_failure: Option<PreconditionFailure>,
    /// [`BadRequest`].
    pub bad_request: Option<BadRequest>,
    /// [`RequestInfo`].
    pub request_info: Option<RequestInfo>,
    /// [`ResourceInfo`].
    pub resource_info: Option<ResourceInfo>,
    /// [`Help`].
    pub help: Option<Help>,
    /// [`LocalizedMessage`].
    pub localized_message: Option<LocalizedMessage>,
    /// Custom payloads and duplicates of standard types, in arrival order.
    pub unknown: Vec<Any>,
}

impl ErrorDetails {
    /// Start with no error details.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the [`ErrorInfo`] payload, replacing an earlier value.
    #[must_use]
    pub fn with_error_info(mut self, error_info: ErrorInfo) -> Self {
        self.error_info = Some(error_info);
        self
    }

    /// Set the [`RetryInfo`] payload, replacing an earlier value.
    #[must_use]
    pub fn with_retry_info(mut self, retry_info: RetryInfo) -> Self {
        self.retry_info = Some(retry_info);
        self
    }

    /// Set the [`DebugInfo`] payload, replacing an earlier value.
    #[must_use]
    pub fn with_debug_info(mut self, debug_info: DebugInfo) -> Self {
        self.debug_info = Some(debug_info);
        self
    }

    /// Set the [`QuotaFailure`] payload, replacing an earlier value.
    #[must_use]
    pub fn with_quota_failure(mut self, quota_failure: QuotaFailure) -> Self {
        self.quota_failure = Some(quota_failure);
        self
    }

    /// Set the [`PreconditionFailure`] payload, replacing an earlier value.
    #[must_use]
    pub fn with_precondition_failure(mut self, precondition_failure: PreconditionFailure) -> Self {
        self.precondition_failure = Some(precondition_failure);
        self
    }

    /// Set the [`BadRequest`] payload, replacing an earlier value.
    #[must_use]
    pub fn with_bad_request(mut self, bad_request: BadRequest) -> Self {
        self.bad_request = Some(bad_request);
        self
    }

    /// Set the [`RequestInfo`] payload, replacing an earlier value.
    #[must_use]
    pub fn with_request_info(mut self, request_info: RequestInfo) -> Self {
        self.request_info = Some(request_info);
        self
    }

    /// Set the [`ResourceInfo`] payload, replacing an earlier value.
    #[must_use]
    pub fn with_resource_info(mut self, resource_info: ResourceInfo) -> Self {
        self.resource_info = Some(resource_info);
        self
    }

    /// Set the [`Help`] payload, replacing an earlier value.
    #[must_use]
    pub fn with_help(mut self, help: Help) -> Self {
        self.help = Some(help);
        self
    }

    /// Set the [`LocalizedMessage`] payload, replacing an earlier value.
    #[must_use]
    pub fn with_localized_message(mut self, localized_message: LocalizedMessage) -> Self {
        self.localized_message = Some(localized_message);
        self
    }

    /// Append a custom or additional payload.
    ///
    /// On decode, the first occurrence of a standard type fills its typed field.
    /// Later occurrences remain in [`Self::unknown`].
    #[must_use]
    pub fn with_unknown(mut self, unknown: Any) -> Self {
        self.unknown.push(unknown);
        self
    }

    /// Pack the standard types in declaration order, followed by [`Self::unknown`].
    ///
    /// Returns [`crate::Code::Internal`] if a typed payload cannot be serialized.
    pub fn to_anys(&self) -> Result<Vec<Any>, crate::Status> {
        let mut out = Vec::new();
        push_named(&mut out, self.error_info.as_ref())?;
        push_named(&mut out, self.retry_info.as_ref())?;
        push_named(&mut out, self.debug_info.as_ref())?;
        push_named(&mut out, self.quota_failure.as_ref())?;
        push_named(&mut out, self.precondition_failure.as_ref())?;
        push_named(&mut out, self.bad_request.as_ref())?;
        push_named(&mut out, self.request_info.as_ref())?;
        push_named(&mut out, self.resource_info.as_ref())?;
        push_named(&mut out, self.help.as_ref())?;
        push_named(&mut out, self.localized_message.as_ref())?;
        out.extend(self.unknown.iter().cloned());
        Ok(out)
    }

    /// Decode the first payload of each standard type.
    ///
    /// Custom payloads and additional occurrences are preserved in [`Self::unknown`]
    /// in arrival order. Invalid bytes in a recognized first payload return
    /// [`crate::Code::Internal`].
    pub fn from_rpc(rpc: &Status) -> Result<Self, crate::Status> {
        let mut out = Self::new();
        for view in rpc.details().iter() {
            match type_name_of(type_url_str(&view)) {
                ErrorInfo::FULL_NAME if out.error_info.is_none() => {
                    out.error_info = Some(view.unpack_payload()?)
                }
                RetryInfo::FULL_NAME if out.retry_info.is_none() => {
                    out.retry_info = Some(view.unpack_payload()?)
                }
                DebugInfo::FULL_NAME if out.debug_info.is_none() => {
                    out.debug_info = Some(view.unpack_payload()?)
                }
                QuotaFailure::FULL_NAME if out.quota_failure.is_none() => {
                    out.quota_failure = Some(view.unpack_payload()?)
                }
                PreconditionFailure::FULL_NAME if out.precondition_failure.is_none() => {
                    out.precondition_failure = Some(view.unpack_payload()?)
                }
                BadRequest::FULL_NAME if out.bad_request.is_none() => {
                    out.bad_request = Some(view.unpack_payload()?)
                }
                RequestInfo::FULL_NAME if out.request_info.is_none() => {
                    out.request_info = Some(view.unpack_payload()?)
                }
                ResourceInfo::FULL_NAME if out.resource_info.is_none() => {
                    out.resource_info = Some(view.unpack_payload()?)
                }
                Help::FULL_NAME if out.help.is_none() => out.help = Some(view.unpack_payload()?),
                LocalizedMessage::FULL_NAME if out.localized_message.is_none() => {
                    out.localized_message = Some(view.unpack_payload()?)
                }
                _ => out.unknown.push(Any::clone(&view)),
            }
        }
        Ok(out)
    }
}

fn push_named<M: pbrs::Serialize + pbrs::MessageName>(
    out: &mut Vec<Any>,
    msg: Option<&M>,
) -> Result<(), crate::Status> {
    if let Some(msg) = msg {
        out.push(Any::pack(msg)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
