use super::{
    Any, BadRequest, DebugInfo, Duration, ErrorDetails, ErrorInfo, FieldViolation, Help,
    LocalizedMessage, PreconditionFailure, QuotaFailure, RequestInfo, ResourceInfo, RetryInfo,
    Status, TYPE_URL_PREFIX, bad_request, help, precondition_failure, quota_failure,
};
use crate::Code;

#[test]
fn pack_unpack_round_trips_error_info() {
    let mut info = ErrorInfo::new();
    info.set_reason("API_DISABLED");
    info.set_domain("googleapis.com");
    info.metadata_mut().insert("resource", "projects/123");
    let any = Any::pack(&info).expect("pack");
    assert!(any.is::<ErrorInfo>());
    assert!(
        any.type_url()
            .to_str()
            .unwrap_or("")
            .starts_with(TYPE_URL_PREFIX)
    );
    let got = any.unpack::<ErrorInfo>().expect("unpack");
    assert_eq!(got.reason().to_str().unwrap_or(""), "API_DISABLED");
    let resource = got
        .metadata()
        .get("resource")
        .and_then(|s| s.to_str().ok().map(str::to_owned));
    assert_eq!(resource.as_deref(), Some("projects/123"));
}

#[test]
fn error_info_with_reason_round_trips() {
    let info = ErrorInfo::with_reason("API_DISABLED", "example.com");
    assert_eq!(info.reason().to_str().unwrap_or(""), "API_DISABLED");
    assert_eq!(info.domain().to_str().unwrap_or(""), "example.com");
    let details = ErrorDetails {
        error_info: Some(info),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::FailedPrecondition, "disabled", &details)
        .expect("encode");
    let got = status.error_info().expect("ErrorInfo");
    assert_eq!(got.reason().to_str().unwrap_or(""), "API_DISABLED");
    assert_eq!(got.domain().to_str().unwrap_or(""), "example.com");
    assert!(status.retry_delay().is_none());
    assert!(status.bad_request().is_none());
    assert!(
        crate::Status::failed_precondition("disabled")
            .error_info()
            .is_none()
    );
}

#[test]
fn error_details_with_error_info_round_trips() {
    let details =
        ErrorDetails::new().with_error_info(ErrorInfo::with_reason("RATE_LIMITED", "example.com"));
    let status = crate::Status::from_error_details(Code::ResourceExhausted, "limited", &details)
        .expect("encode");
    let got = status.error_info().expect("ErrorInfo");
    assert_eq!(got.reason().to_str().unwrap_or(""), "RATE_LIMITED");
    assert_eq!(got.domain().to_str().unwrap_or(""), "example.com");
    assert!(status.retry_delay().is_none());
    assert!(status.bad_request().is_none());
}

#[test]
fn error_details_with_retry_info_round_trips() {
    let details = ErrorDetails::new().with_retry_info(RetryInfo::with_retry_delay(
        std::time::Duration::from_millis(250),
    ));
    let status =
        crate::Status::from_error_details(Code::Unavailable, "backend", &details).expect("encode");
    assert_eq!(
        status.retry_delay(),
        Some(std::time::Duration::from_millis(250))
    );
    assert!(status.error_info().is_none());
    assert!(status.bad_request().is_none());
}

#[test]
fn error_details_with_debug_info_round_trips() {
    let details =
        ErrorDetails::new().with_debug_info(DebugInfo::with_stack("rpc.rs:4", "deadline"));
    let status =
        crate::Status::from_error_details(Code::Internal, "boom", &details).expect("encode");
    let got = status.debug_info().expect("DebugInfo");
    assert_eq!(got.detail().to_str().unwrap_or(""), "deadline");
    assert_eq!(
        got.stack_entries()
            .get(0)
            .expect("frame")
            .to_str()
            .unwrap_or(""),
        "rpc.rs:4"
    );
    assert!(status.retry_delay().is_none());
    assert!(status.help().is_none());
}

#[test]
fn error_details_with_quota_failure_round_trips() {
    let details =
        ErrorDetails::new().with_quota_failure(QuotaFailure::with_violation("client:3", "qps"));
    let status = crate::Status::from_error_details(Code::ResourceExhausted, "over", &details)
        .expect("encode");
    assert!(!status.is_retryable());
    let got = status.quota_failure().expect("QuotaFailure");
    let subject = got.violations().get(0).expect("subject");
    assert_eq!(subject.subject().to_str().unwrap_or(""), "client:3");
    assert_eq!(subject.description().to_str().unwrap_or(""), "qps");
    assert!(status.debug_info().is_none());
    assert!(status.bad_request().is_none());
}

#[test]
fn error_details_with_precondition_failure_round_trips() {
    let details = ErrorDetails::new().with_precondition_failure(
        PreconditionFailure::with_violation("IAM", "user:3", "expired"),
    );
    let status = crate::Status::from_error_details(Code::FailedPrecondition, "denied", &details)
        .expect("encode");
    assert!(!status.is_retryable());
    let got = status.precondition_failure().expect("PreconditionFailure");
    let violation = got.violations().get(0).expect("violation");
    assert_eq!(violation.r#type().to_str().unwrap_or(""), "IAM");
    assert_eq!(violation.subject().to_str().unwrap_or(""), "user:3");
    assert_eq!(violation.description().to_str().unwrap_or(""), "expired");
    assert!(status.quota_failure().is_none());
    assert!(status.help().is_none());
}

#[test]
fn error_details_with_bad_request_round_trips() {
    let details = ErrorDetails::new().with_bad_request(BadRequest::with_field("sku", "unknown"));
    let status =
        crate::Status::from_error_details(Code::InvalidArgument, "bad", &details).expect("encode");
    let got = status.bad_request().expect("BadRequest");
    let field = got.field_violations().get(0).expect("field");
    assert_eq!(field.field().to_str().unwrap_or(""), "sku");
    assert_eq!(field.description().to_str().unwrap_or(""), "unknown");
    assert!(status.precondition_failure().is_none());
    assert!(status.error_info().is_none());
}

#[test]
fn error_details_with_request_info_round_trips() {
    let details =
        ErrorDetails::new().with_request_info(RequestInfo::with_request_id("req-9", "encrypted"));
    let status =
        crate::Status::from_error_details(Code::Internal, "boom", &details).expect("encode");
    let got = status.request_info().expect("RequestInfo");
    assert_eq!(got.request_id().to_str().unwrap_or(""), "req-9");
    assert_eq!(got.serving_data().to_str().unwrap_or(""), "encrypted");
    assert!(status.bad_request().is_none());
    assert!(status.error_info().is_none());
}

#[test]
fn error_details_with_resource_info_round_trips() {
    let details = ErrorDetails::new().with_resource_info(ResourceInfo::with_resource(
        "sqladmin.googleapis.com/Instance",
        "projects/1/instances/a",
        "project:1",
    ));
    let status =
        crate::Status::from_error_details(Code::NotFound, "gone", &details).expect("encode");
    let got = status.resource_info().expect("ResourceInfo");
    assert_eq!(
        got.resource_name().to_str().unwrap_or(""),
        "projects/1/instances/a"
    );
    assert!(status.request_info().is_none());
    assert!(status.quota_failure().is_none());
}

#[test]
fn error_details_with_help_round_trips() {
    let details =
        ErrorDetails::new().with_help(Help::with_link("quota docs", "https://example.com/quota"));
    let status =
        crate::Status::from_error_details(Code::Unavailable, "backend", &details).expect("encode");
    assert!(status.is_retryable());
    let got = status.help().expect("Help");
    let link = got.links().get(0).expect("link");
    assert_eq!(
        link.url().to_str().unwrap_or(""),
        "https://example.com/quota"
    );
    assert!(status.resource_info().is_none());
    assert!(status.localized_message().is_none());
}

#[test]
fn error_details_with_localized_message_round_trips() {
    let details = ErrorDetails::new()
        .with_localized_message(LocalizedMessage::with_locale("fr-FR", "introuvable"));
    let status =
        crate::Status::from_error_details(Code::NotFound, "not found", &details).expect("encode");
    assert_eq!(status.message(), "not found");
    let got = status.localized_message().expect("LocalizedMessage");
    assert_eq!(got.locale().to_str().unwrap_or(""), "fr-FR");
    assert_eq!(got.message().to_str().unwrap_or(""), "introuvable");
    assert!(status.help().is_none());
    assert!(status.precondition_failure().is_none());
}

#[test]
fn error_details_with_unknown_round_trips() {
    let mut extra = crate::HelloRequest::new();
    extra.set_name("custom");
    let details = ErrorDetails::new().with_unknown(Any::pack(&extra).expect("pack hello"));
    let status = crate::Status::from_error_details(Code::FailedPrecondition, "disabled", &details)
        .expect("encode");
    let bag = status.error_details().expect("bag");
    assert_eq!(bag.unknown.len(), 1);
    let hello = bag
        .unknown
        .first()
        .expect("custom Any")
        .unpack::<crate::HelloRequest>()
        .expect("hello");
    assert_eq!(hello.name().to_str().unwrap_or(""), "custom");
    assert!(status.localized_message().is_none());
    assert!(status.error_info().is_none());
}

#[test]
fn error_info_with_metadata_round_trips() {
    let info = ErrorInfo::with_reason("API_DISABLED", "example.com")
        .with_metadata("resource", "projects/123");
    let details = ErrorDetails {
        error_info: Some(info),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::FailedPrecondition, "disabled", &details)
        .expect("encode");
    let got = status.error_info().expect("ErrorInfo");
    assert_eq!(got.reason().to_str().unwrap_or(""), "API_DISABLED");
    assert_eq!(got.domain().to_str().unwrap_or(""), "example.com");
    let resource = got
        .metadata()
        .get("resource")
        .and_then(|s| s.to_str().ok().map(str::to_owned));
    assert_eq!(resource.as_deref(), Some("projects/123"));
    assert!(status.request_info().is_none());
}

#[test]
fn unpack_rejects_the_wrong_type() {
    let mut info = ErrorInfo::new();
    info.set_reason("X");
    let any = Any::pack(&info).expect("pack");
    let err = any.unpack::<super::DebugInfo>().expect_err("wrong type");
    assert_eq!(err.code(), Code::InvalidArgument);
}

#[test]
fn custom_prefix_still_unpacks() {
    let mut info = ErrorInfo::new();
    info.set_reason("STOCKOUT");
    let any = Any::pack_with(format!("example.com/{}", ErrorInfo::FULL_NAME), &info).expect("pack");
    assert!(any.is::<ErrorInfo>());
    assert_eq!(
        any.unpack::<ErrorInfo>()
            .expect("unpack")
            .reason()
            .to_str()
            .unwrap_or(""),
        "STOCKOUT"
    );
}

#[test]
fn google_rpc_status_carries_packed_details() {
    let mut info = ErrorInfo::new();
    info.set_reason("QUOTA");
    let rpc = Status::with_details(
        Code::ResourceExhausted,
        "quota",
        [Any::pack(&info).expect("pack")],
    );
    assert_eq!(rpc.code(), Code::ResourceExhausted.to_i32());
    assert_eq!(rpc.details().len(), 1);
    let got = rpc
        .details()
        .get(0)
        .expect("one")
        .unpack::<ErrorInfo>()
        .expect("unpack");
    assert_eq!(got.reason().to_str().unwrap_or(""), "QUOTA");
}

#[test]
fn error_details_round_trips_known_and_unknown() {
    use super::ErrorDetails;
    use crate::HelloRequest;

    let mut info = ErrorInfo::new();
    info.set_reason("API_DISABLED");
    let mut extra = HelloRequest::new();
    extra.set_name("custom");
    let bag = ErrorDetails {
        error_info: Some(info),
        unknown: vec![Any::pack(&extra).expect("pack hello")],
        ..ErrorDetails::default()
    };
    let rpc = Status::with_details(
        Code::FailedPrecondition,
        "disabled",
        bag.to_anys().expect("anys"),
    );
    let got = ErrorDetails::from_rpc(&rpc).expect("decode");
    assert_eq!(
        got.error_info
            .as_ref()
            .expect("info")
            .reason()
            .to_str()
            .unwrap_or(""),
        "API_DISABLED"
    );
    assert_eq!(got.unknown.len(), 1);
    let hello = got
        .unknown
        .first()
        .expect("custom Any")
        .unpack::<HelloRequest>()
        .expect("hello");
    assert_eq!(hello.name().to_str().unwrap_or(""), "custom");
}

#[test]
fn nested_detail_types_round_trip_through_error_details() {
    let mut field = bad_request::FieldViolation::new();
    field.set_field("name");
    field.set_description("required");
    let mut bad = BadRequest::new();
    bad.set_field_violations([field]);

    let mut quota_v = quota_failure::Violation::new();
    quota_v.set_subject("project:1");
    quota_v.set_description("tokens");
    let mut quota = QuotaFailure::new();
    quota.set_violations([quota_v]);

    let mut pre_v = precondition_failure::Violation::new();
    pre_v.set_subject("TOS");
    pre_v.set_description("unsigned");
    let mut pre = PreconditionFailure::new();
    pre.set_violations([pre_v]);

    let mut link = help::Link::new();
    link.set_description("docs");
    link.set_url("https://example.com/quota");
    let mut help_msg = Help::new();
    help_msg.set_links([link]);

    let retry = RetryInfo::with_retry_delay(std::time::Duration::from_millis(1500));
    assert_eq!(
        retry.retry_delay().try_to_std().expect("delay"),
        std::time::Duration::from_millis(1500)
    );

    let bag = ErrorDetails {
        bad_request: Some(bad),
        quota_failure: Some(quota),
        precondition_failure: Some(pre),
        help: Some(help_msg),
        retry_info: Some(retry),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::InvalidArgument, "bad", &bag).expect("encode");
    let got = status.error_details().expect("decode");

    let field = got
        .bad_request
        .as_ref()
        .expect("bad_request")
        .field_violations()
        .get(0)
        .expect("field");
    assert_eq!(field.field().to_str().unwrap_or(""), "name");
    assert_eq!(field.description().to_str().unwrap_or(""), "required");

    let quota_v = got
        .quota_failure
        .as_ref()
        .expect("quota")
        .violations()
        .get(0)
        .expect("qv");
    assert_eq!(quota_v.subject().to_str().unwrap_or(""), "project:1");

    let pre_v = got
        .precondition_failure
        .as_ref()
        .expect("pre")
        .violations()
        .get(0)
        .expect("pv");
    assert_eq!(pre_v.subject().to_str().unwrap_or(""), "TOS");

    let link = got
        .help
        .as_ref()
        .expect("help")
        .links()
        .get(0)
        .expect("link");
    assert_eq!(
        link.url().to_str().unwrap_or(""),
        "https://example.com/quota"
    );

    assert_eq!(
        got.retry_info
            .as_ref()
            .expect("retry")
            .retry_delay()
            .try_to_std()
            .expect("delay"),
        std::time::Duration::from_millis(1500)
    );
}

#[test]
fn protobuf_duration_rejects_negative() {
    let mut delay = Duration::new();
    delay.set_seconds(-1);
    let err = delay.try_to_std().expect_err("negative");
    assert_eq!(err.code(), Code::InvalidArgument);
}

#[test]
fn bad_request_with_field_round_trips() {
    let violation = FieldViolation::with_field("name", "required");
    assert_eq!(violation.field().to_str().unwrap_or(""), "name");
    assert_eq!(violation.description().to_str().unwrap_or(""), "required");
    let bad = BadRequest::with_field("email", "invalid");
    let details = ErrorDetails {
        bad_request: Some(bad),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::InvalidArgument, "bad", &details).expect("encode");
    let got = status.bad_request().expect("BadRequest");
    let field = got.field_violations().get(0).expect("field");
    assert_eq!(field.field().to_str().unwrap_or(""), "email");
    assert_eq!(field.description().to_str().unwrap_or(""), "invalid");
}

#[test]
fn bad_request_with_field_entry_round_trips() {
    let bad = BadRequest::with_field("name", "required").with_field_entry("email", "invalid");
    assert_eq!(
        bad.field_violations()
            .get(0)
            .expect("first")
            .field()
            .to_str()
            .unwrap_or(""),
        "name"
    );
    assert_eq!(
        bad.field_violations()
            .get(1)
            .expect("second")
            .field()
            .to_str()
            .unwrap_or(""),
        "email"
    );
    let details = ErrorDetails {
        bad_request: Some(bad),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::InvalidArgument, "bad", &details).expect("encode");
    let got = status.bad_request().expect("BadRequest");
    let field = got.field_violations().get(1).expect("field");
    assert_eq!(field.field().to_str().unwrap_or(""), "email");
    assert!(status.error_info().is_none());
    assert!(status.help().is_none());
}

#[test]
fn field_violation_with_reason_round_trips() {
    let violation = FieldViolation::with_field("name", "required").with_reason("REQUIRED");
    assert_eq!(violation.field().to_str().unwrap_or(""), "name");
    assert_eq!(violation.description().to_str().unwrap_or(""), "required");
    assert_eq!(violation.reason().to_str().unwrap_or(""), "REQUIRED");
    let mut bad = BadRequest::new();
    bad.set_field_violations([violation]);
    let details = ErrorDetails {
        bad_request: Some(bad),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::InvalidArgument, "bad", &details).expect("encode");
    let got = status.bad_request().expect("BadRequest");
    let field = got.field_violations().get(0).expect("field");
    assert_eq!(field.reason().to_str().unwrap_or(""), "REQUIRED");
    assert!(field.localized_message_opt().is_none());
    assert!(status.error_info().is_none());
}

#[test]
fn field_violation_with_localized_message_round_trips() {
    let violation = FieldViolation::with_field("name", "required")
        .with_localized_message(LocalizedMessage::with_locale("fr-FR", "requis"));
    assert_eq!(violation.field().to_str().unwrap_or(""), "name");
    let local = violation.localized_message_opt().expect("locale");
    assert_eq!(local.locale().to_str().unwrap_or(""), "fr-FR");
    assert_eq!(local.message().to_str().unwrap_or(""), "requis");
    let mut bad = BadRequest::new();
    bad.set_field_violations([violation]);
    let details = ErrorDetails {
        bad_request: Some(bad),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::InvalidArgument, "bad", &details).expect("encode");
    let got = status.bad_request().expect("BadRequest");
    let field = got.field_violations().get(0).expect("field");
    let local = field.localized_message_opt().expect("locale");
    assert_eq!(local.locale().to_str().unwrap_or(""), "fr-FR");
    assert_eq!(local.message().to_str().unwrap_or(""), "requis");
    assert!(status.localized_message().is_none());
}

#[test]
fn quota_failure_with_violation_round_trips() {
    let violation = quota_failure::Violation::with_subject("project:1", "tokens");
    assert_eq!(violation.subject().to_str().unwrap_or(""), "project:1");
    assert_eq!(violation.description().to_str().unwrap_or(""), "tokens");
    let quota = QuotaFailure::with_violation("client:9", "qps");
    let details = ErrorDetails {
        quota_failure: Some(quota),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::ResourceExhausted, "quota", &details)
        .expect("encode");
    assert!(!status.is_retryable());
    let got = status.quota_failure().expect("QuotaFailure");
    let subject = got.violations().get(0).expect("subject");
    assert_eq!(subject.subject().to_str().unwrap_or(""), "client:9");
    assert_eq!(subject.description().to_str().unwrap_or(""), "qps");
    assert!(status.retry_delay().is_none());
    assert!(status.bad_request().is_none());
}

#[test]
fn quota_failure_with_violation_entry_round_trips() {
    let packed =
        QuotaFailure::with_violation("project:1", "tokens").with_violation_entry("client:9", "qps");
    assert_eq!(
        packed
            .violations()
            .get(0)
            .expect("first")
            .subject()
            .to_str()
            .unwrap_or(""),
        "project:1"
    );
    assert_eq!(
        packed
            .violations()
            .get(1)
            .expect("second")
            .subject()
            .to_str()
            .unwrap_or(""),
        "client:9"
    );
    let details = ErrorDetails {
        quota_failure: Some(packed),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::ResourceExhausted, "quota", &details)
        .expect("encode");
    assert!(!status.is_retryable());
    let got = status.quota_failure().expect("QuotaFailure");
    let extra = got.violations().get(1).expect("subject");
    assert_eq!(extra.subject().to_str().unwrap_or(""), "client:9");
    assert_eq!(extra.description().to_str().unwrap_or(""), "qps");
    assert!(status.bad_request().is_none());
    assert!(status.help().is_none());
}

#[test]
fn quota_failure_with_api_service_round_trips() {
    let violation = quota_failure::Violation::with_subject("project:1", "tokens")
        .with_api_service("compute.googleapis.com");
    assert_eq!(violation.subject().to_str().unwrap_or(""), "project:1");
    assert_eq!(violation.description().to_str().unwrap_or(""), "tokens");
    assert_eq!(
        violation.api_service().to_str().unwrap_or(""),
        "compute.googleapis.com"
    );
    let mut quota = QuotaFailure::new();
    quota.set_violations([violation]);
    let details = ErrorDetails {
        quota_failure: Some(quota),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::ResourceExhausted, "quota", &details)
        .expect("encode");
    let got = status.quota_failure().expect("QuotaFailure");
    let subject = got.violations().get(0).expect("subject");
    assert_eq!(subject.subject().to_str().unwrap_or(""), "project:1");
    assert_eq!(
        subject.api_service().to_str().unwrap_or(""),
        "compute.googleapis.com"
    );
    assert!(status.error_info().is_none());
    assert!(status.bad_request().is_none());
}

#[test]
fn quota_failure_with_quota_metric_round_trips() {
    let violation = quota_failure::Violation::with_subject("project:1", "tokens")
        .with_quota_metric("compute.googleapis.com/cpus");
    assert_eq!(violation.subject().to_str().unwrap_or(""), "project:1");
    assert_eq!(
        violation.quota_metric().to_str().unwrap_or(""),
        "compute.googleapis.com/cpus"
    );
    let mut quota = QuotaFailure::new();
    quota.set_violations([violation]);
    let details = ErrorDetails {
        quota_failure: Some(quota),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::ResourceExhausted, "quota", &details)
        .expect("encode");
    let got = status.quota_failure().expect("QuotaFailure");
    let subject = got.violations().get(0).expect("subject");
    assert_eq!(
        subject.quota_metric().to_str().unwrap_or(""),
        "compute.googleapis.com/cpus"
    );
    assert!(subject.api_service().to_str().unwrap_or("").is_empty());
    assert!(status.error_info().is_none());
}

#[test]
fn quota_failure_with_quota_id_round_trips() {
    let violation = quota_failure::Violation::with_subject("project:1", "tokens")
        .with_quota_id("CPUS-PER-PROJECT");
    assert_eq!(violation.subject().to_str().unwrap_or(""), "project:1");
    assert_eq!(
        violation.quota_id().to_str().unwrap_or(""),
        "CPUS-PER-PROJECT"
    );
    let mut quota = QuotaFailure::new();
    quota.set_violations([violation]);
    let details = ErrorDetails {
        quota_failure: Some(quota),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::ResourceExhausted, "quota", &details)
        .expect("encode");
    let got = status.quota_failure().expect("QuotaFailure");
    let subject = got.violations().get(0).expect("subject");
    assert_eq!(
        subject.quota_id().to_str().unwrap_or(""),
        "CPUS-PER-PROJECT"
    );
    assert!(subject.quota_metric().to_str().unwrap_or("").is_empty());
    assert!(status.error_info().is_none());
}

#[test]
fn quota_failure_with_quota_dimension_round_trips() {
    let violation = quota_failure::Violation::with_subject("project:1", "tokens")
        .with_quota_dimension("region", "us-central1");
    let region = violation
        .quota_dimensions()
        .get("region")
        .and_then(|s| s.to_str().ok().map(str::to_owned));
    assert_eq!(region.as_deref(), Some("us-central1"));
    let mut quota = QuotaFailure::new();
    quota.set_violations([violation]);
    let details = ErrorDetails {
        quota_failure: Some(quota),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::ResourceExhausted, "quota", &details)
        .expect("encode");
    let got = status.quota_failure().expect("QuotaFailure");
    let region = got
        .violations()
        .get(0)
        .expect("subject")
        .quota_dimensions()
        .get("region")
        .and_then(|s| s.to_str().ok().map(str::to_owned));
    assert_eq!(region.as_deref(), Some("us-central1"));
    assert!(status.error_info().is_none());
}

#[test]
fn quota_failure_with_quota_value_round_trips() {
    let violation =
        quota_failure::Violation::with_subject("project:1", "tokens").with_quota_value(8);
    assert_eq!(violation.subject().to_str().unwrap_or(""), "project:1");
    assert_eq!(violation.quota_value(), 8);
    let mut quota = QuotaFailure::new();
    quota.set_violations([violation]);
    let details = ErrorDetails {
        quota_failure: Some(quota),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::ResourceExhausted, "quota", &details)
        .expect("encode");
    let got = status.quota_failure().expect("QuotaFailure");
    let subject = got.violations().get(0).expect("subject");
    assert_eq!(subject.quota_value(), 8);
    assert!(!subject.has_future_quota_value());
    assert!(status.retry_delay().is_none());
    assert!(status.error_info().is_none());
}

#[test]
fn quota_failure_with_future_quota_value_round_trips() {
    let violation =
        quota_failure::Violation::with_subject("project:1", "tokens").with_future_quota_value(16);
    assert_eq!(violation.subject().to_str().unwrap_or(""), "project:1");
    assert!(violation.has_future_quota_value());
    assert_eq!(violation.future_quota_value(), 16);
    assert_eq!(violation.quota_value(), 0);
    let mut quota = QuotaFailure::new();
    quota.set_violations([violation]);
    let details = ErrorDetails {
        quota_failure: Some(quota),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::ResourceExhausted, "quota", &details)
        .expect("encode");
    let got = status.quota_failure().expect("QuotaFailure");
    let subject = got.violations().get(0).expect("subject");
    assert!(subject.has_future_quota_value());
    assert_eq!(subject.future_quota_value(), 16);
    assert_eq!(subject.quota_value(), 0);
    assert!(status.retry_delay().is_none());
    assert!(status.error_info().is_none());
}

#[test]
fn precondition_failure_with_violation_round_trips() {
    let violation =
        precondition_failure::Violation::with_type("TOS", "google.com/cloud", "unsigned");
    assert_eq!(violation.r#type().to_str().unwrap_or(""), "TOS");
    assert_eq!(
        violation.subject().to_str().unwrap_or(""),
        "google.com/cloud"
    );
    assert_eq!(violation.description().to_str().unwrap_or(""), "unsigned");
    let pre =
        PreconditionFailure::with_violation("googleapis.com/iam/resource", "user:9", "missing");
    let details = ErrorDetails {
        precondition_failure: Some(pre),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::FailedPrecondition, "tos", &details)
        .expect("encode");
    assert!(!status.is_retryable());
    let got = status.precondition_failure().expect("PreconditionFailure");
    let violation = got.violations().get(0).expect("violation");
    assert_eq!(
        violation.r#type().to_str().unwrap_or(""),
        "googleapis.com/iam/resource"
    );
    assert_eq!(violation.subject().to_str().unwrap_or(""), "user:9");
    assert_eq!(violation.description().to_str().unwrap_or(""), "missing");
    assert!(status.retry_delay().is_none());
    assert!(status.quota_failure().is_none());
    assert!(status.bad_request().is_none());
}

#[test]
fn precondition_failure_with_violation_entry_round_trips() {
    let packed = PreconditionFailure::with_violation("TOS", "google.com/cloud", "unsigned")
        .with_violation_entry("googleapis.com/iam/resource", "user:9", "missing");
    assert_eq!(
        packed
            .violations()
            .get(0)
            .expect("first")
            .r#type()
            .to_str()
            .unwrap_or(""),
        "TOS"
    );
    assert_eq!(
        packed
            .violations()
            .get(1)
            .expect("second")
            .r#type()
            .to_str()
            .unwrap_or(""),
        "googleapis.com/iam/resource"
    );
    let details = ErrorDetails {
        precondition_failure: Some(packed),
        ..ErrorDetails::default()
    };
    let status = crate::Status::from_error_details(Code::FailedPrecondition, "tos", &details)
        .expect("encode");
    assert!(!status.is_retryable());
    let got = status.precondition_failure().expect("PreconditionFailure");
    let extra = got.violations().get(1).expect("violation");
    assert_eq!(
        extra.r#type().to_str().unwrap_or(""),
        "googleapis.com/iam/resource"
    );
    assert_eq!(extra.subject().to_str().unwrap_or(""), "user:9");
    assert_eq!(extra.description().to_str().unwrap_or(""), "missing");
    assert!(status.quota_failure().is_none());
    assert!(status.help().is_none());
}

#[test]
fn help_with_link_round_trips() {
    let link = help::Link::with_url("quota docs", "https://example.com/quota");
    assert_eq!(link.description().to_str().unwrap_or(""), "quota docs");
    assert_eq!(
        link.url().to_str().unwrap_or(""),
        "https://example.com/quota"
    );
    let packed = Help::with_link("retry", "https://example.com/retry");
    let details = ErrorDetails {
        help: Some(packed),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::Unavailable, "backend", &details).expect("encode");
    assert!(status.is_retryable());
    let got = status.help().expect("Help");
    let link = got.links().get(0).expect("link");
    assert_eq!(link.description().to_str().unwrap_or(""), "retry");
    assert_eq!(
        link.url().to_str().unwrap_or(""),
        "https://example.com/retry"
    );
    assert!(status.retry_delay().is_none());
    assert!(status.precondition_failure().is_none());
    assert!(status.quota_failure().is_none());
}

#[test]
fn help_with_link_entry_round_trips() {
    let packed = Help::with_link("quota docs", "https://example.com/quota")
        .with_link_entry("retry", "https://example.com/retry");
    assert_eq!(
        packed
            .links()
            .get(0)
            .expect("first")
            .url()
            .to_str()
            .unwrap_or(""),
        "https://example.com/quota"
    );
    assert_eq!(
        packed
            .links()
            .get(1)
            .expect("second")
            .url()
            .to_str()
            .unwrap_or(""),
        "https://example.com/retry"
    );
    let details = ErrorDetails {
        help: Some(packed),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::Unavailable, "backend", &details).expect("encode");
    let got = status.help().expect("Help");
    let link = got.links().get(1).expect("link");
    assert_eq!(
        link.url().to_str().unwrap_or(""),
        "https://example.com/retry"
    );
    assert!(status.localized_message().is_none());
    assert!(status.precondition_failure().is_none());
}

#[test]
fn localized_message_with_locale_round_trips() {
    let local = LocalizedMessage::with_locale("fr-FR", "introuvable");
    assert_eq!(local.locale().to_str().unwrap_or(""), "fr-FR");
    assert_eq!(local.message().to_str().unwrap_or(""), "introuvable");
    let details = ErrorDetails {
        localized_message: Some(local),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::NotFound, "not found", &details).expect("encode");
    assert_eq!(status.message(), "not found");
    let got = status.localized_message().expect("LocalizedMessage");
    assert_eq!(got.locale().to_str().unwrap_or(""), "fr-FR");
    assert_eq!(got.message().to_str().unwrap_or(""), "introuvable");
    assert!(status.help().is_none());
    assert!(status.precondition_failure().is_none());
}

#[test]
fn request_info_with_request_id_round_trips() {
    let info = RequestInfo::with_request_id("req-9", "encrypted");
    assert_eq!(info.request_id().to_str().unwrap_or(""), "req-9");
    assert_eq!(info.serving_data().to_str().unwrap_or(""), "encrypted");
    let details = ErrorDetails {
        request_info: Some(info),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::Internal, "boom", &details).expect("encode");
    let got = status.request_info().expect("RequestInfo");
    assert_eq!(got.request_id().to_str().unwrap_or(""), "req-9");
    assert_eq!(got.serving_data().to_str().unwrap_or(""), "encrypted");
    assert!(status.error_info().is_none());
    assert!(status.help().is_none());
    assert!(status.localized_message().is_none());
}

#[test]
fn resource_info_with_resource_round_trips() {
    let info = ResourceInfo::with_resource(
        "sqladmin.googleapis.com/Instance",
        "projects/1/instances/a",
        "project:1",
    );
    assert_eq!(
        info.resource_type().to_str().unwrap_or(""),
        "sqladmin.googleapis.com/Instance"
    );
    assert_eq!(
        info.resource_name().to_str().unwrap_or(""),
        "projects/1/instances/a"
    );
    assert_eq!(info.owner().to_str().unwrap_or(""), "project:1");
    let details = ErrorDetails {
        resource_info: Some(info),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::NotFound, "gone", &details).expect("encode");
    let got = status.resource_info().expect("ResourceInfo");
    assert_eq!(
        got.resource_name().to_str().unwrap_or(""),
        "projects/1/instances/a"
    );
    assert!(status.quota_failure().is_none());
    assert!(status.request_info().is_none());
}

#[test]
fn resource_info_with_description_round_trips() {
    let info = ResourceInfo::with_resource(
        "sqladmin.googleapis.com/Instance",
        "projects/1/instances/a",
        "project:1",
    )
    .with_description("Cloud SQL instance");
    assert_eq!(
        info.resource_name().to_str().unwrap_or(""),
        "projects/1/instances/a"
    );
    assert_eq!(
        info.description().to_str().unwrap_or(""),
        "Cloud SQL instance"
    );
    let details = ErrorDetails {
        resource_info: Some(info),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::NotFound, "gone", &details).expect("encode");
    let got = status.resource_info().expect("ResourceInfo");
    assert_eq!(
        got.description().to_str().unwrap_or(""),
        "Cloud SQL instance"
    );
    assert!(status.debug_info().is_none());
    assert!(status.help().is_none());
}

#[test]
fn debug_info_with_stack_round_trips() {
    let debug = DebugInfo::with_stack("handler.rs:9", "nil pointer");
    assert_eq!(
        debug
            .stack_entries()
            .get(0)
            .expect("frame")
            .to_str()
            .unwrap_or(""),
        "handler.rs:9"
    );
    assert_eq!(debug.detail().to_str().unwrap_or(""), "nil pointer");
    let details = ErrorDetails {
        debug_info: Some(debug),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::Internal, "boom", &details).expect("encode");
    let got = status.debug_info().expect("DebugInfo");
    assert_eq!(
        got.stack_entries()
            .get(0)
            .expect("frame")
            .to_str()
            .unwrap_or(""),
        "handler.rs:9"
    );
    assert_eq!(got.detail().to_str().unwrap_or(""), "nil pointer");
    assert!(status.localized_message().is_none());
    assert!(status.help().is_none());
}

#[test]
fn debug_info_with_stack_entry_round_trips() {
    let debug = DebugInfo::with_stack("handler.rs:9", "nil pointer").with_stack_entry("rpc.rs:4");
    assert_eq!(
        debug
            .stack_entries()
            .get(0)
            .expect("frame")
            .to_str()
            .unwrap_or(""),
        "handler.rs:9"
    );
    assert_eq!(
        debug
            .stack_entries()
            .get(1)
            .expect("frame")
            .to_str()
            .unwrap_or(""),
        "rpc.rs:4"
    );
    assert_eq!(debug.detail().to_str().unwrap_or(""), "nil pointer");
    let details = ErrorDetails {
        debug_info: Some(debug),
        ..ErrorDetails::default()
    };
    let status =
        crate::Status::from_error_details(Code::Internal, "boom", &details).expect("encode");
    let got = status.debug_info().expect("DebugInfo");
    assert_eq!(
        got.stack_entries()
            .get(1)
            .expect("frame")
            .to_str()
            .unwrap_or(""),
        "rpc.rs:4"
    );
    assert!(status.localized_message().is_none());
    assert!(status.help().is_none());
}

#[test]
fn only_the_first_known_detail_is_decoded() {
    let info = ErrorInfo::with_reason("FROZEN", "accounts.example.com");
    let first = Any::pack_with("custom/google.rpc.ErrorInfo", &info).expect("pack");
    let other = Any::pack(&crate::HelloRequest::new()).expect("custom type");
    let mut invalid = first.clone();
    invalid.set_value(vec![0x80_u8]);
    let rpc = Status::with_details(
        Code::Aborted,
        "frozen",
        [first, other.clone(), invalid.clone()],
    );
    let decoded = ErrorDetails::from_rpc(&rpc).expect("duplicate stays opaque");
    assert_eq!(decoded.error_info, Some(info));
    assert_eq!(decoded.unknown, [other, invalid.clone()]);

    let broken = Status::with_details(Code::Aborted, "invalid", [invalid]);
    let error = ErrorDetails::from_rpc(&broken).expect_err("first payload is invalid");
    assert_eq!(error.code(), Code::Internal);
}
