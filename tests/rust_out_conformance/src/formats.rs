//! Descriptor-backed JSON/text adapter. Every successful conversion passes
//! through Google's generated message type and the Rust binary kernel.
use crate::conformance_rust_proto::{
    ConformanceRequest, ConformanceResponse, TestCategory, WireFormat,
};
use protobuf::{DescriptorPool, DynamicMessage, Message, MessageName, ParseError, SerializeError};
use std::sync::Arc;

pub(super) type Handler = fn(&ConformanceRequest, &Arc<DescriptorPool>) -> ConformanceResponse;

pub(super) fn pool() -> Arc<DescriptorPool> {
    let descriptors = include_bytes!(concat!(env!("OUT_DIR"), "/schemas.fds"));
    Arc::new(DescriptorPool::from_file_descriptor_set(descriptors).unwrap())
}

pub(super) fn handle(req: &ConformanceRequest, pool: &Arc<DescriptorPool>) -> ConformanceResponse {
    let name = req.message_type().as_bytes();
    if let Some((_, handler)) = crate::FORMAT_HANDLERS
        .iter()
        .find(|(ty, _)| ty.as_bytes() == name)
    {
        return handler(req, pool);
    }
    let mut response = ConformanceResponse::new();
    response.set_skipped("unknown message type");
    response
}

pub(super) fn roundtrip<T: Message + MessageName>(
    req: &ConformanceRequest,
    pool: &Arc<DescriptorPool>,
) -> ConformanceResponse {
    let mut response = ConformanceResponse::new();
    match decode::<T>(req, pool) {
        Ok(message) => {
            if let Err(error) = encode(req, pool, &message, &mut response) {
                response.set_serialize_error(error.to_string());
            }
        }
        Err(_) => response.set_parse_error("failed to parse message"),
    }
    response
}

fn decode<T: Message + MessageName>(
    req: &ConformanceRequest,
    pool: &Arc<DescriptorPool>,
) -> Result<T, ParseError> {
    if let Some(bytes) = req.protobuf_payload_opt() {
        return T::parse(bytes);
    }
    let desc = pool.get_message(T::FULL_NAME).ok_or(ParseError)?;
    let message = if let Some(json) = req.json_payload_opt() {
        DynamicMessage::from_json_with_pool(
            desc,
            Some(pool.clone()),
            json.to_str().map_err(|_| ParseError)?,
            req.test_category() == TestCategory::JsonIgnoreUnknownParsingTest,
        )?
    } else if let Some(text) = req.text_payload_opt() {
        DynamicMessage::from_text_with_pool(
            desc,
            Some(pool.clone()),
            text.to_str().map_err(|_| ParseError)?,
        )?
    } else {
        return Err(ParseError);
    };
    message.to_message()
}

fn encode<T: Message + MessageName>(
    req: &ConformanceRequest,
    pool: &Arc<DescriptorPool>,
    message: &T,
    response: &mut ConformanceResponse,
) -> Result<(), SerializeError> {
    match req.requested_output_format() {
        WireFormat::Protobuf => response.set_protobuf_payload(message.serialize()?),
        WireFormat::Json => response
            .set_json_payload(DynamicMessage::from_message(pool.clone(), message)?.to_json()?),
        WireFormat::TextFormat => {
            let dynamic = DynamicMessage::from_message(pool.clone(), message)?;
            let text = if req.print_unknown_fields() {
                dynamic.to_text_with_unknown()
            } else {
                dynamic.to_text()
            }?;
            response.set_text_payload(text);
        }
        _ => response.set_skipped("unsupported output format"),
    }
    Ok(())
}

#[test]
fn typed_conversion_checks_the_descriptor_before_reinterpreting_identical_wire() {
    use crate::wkt_duration::Duration;
    use crate::wkt_timestamp::Timestamp;
    use protobuf::prelude::*;

    let pool = pool();
    let mut timestamp = Timestamp::new();
    timestamp.set_seconds(10);
    timestamp.set_nanos(42);
    let bytes = timestamp.serialize().unwrap();
    assert!(Duration::parse(&bytes).is_ok());

    let dynamic = DynamicMessage::from_message(pool, &timestamp).unwrap();
    assert_eq!(
        dynamic
            .to_message::<Timestamp>()
            .unwrap()
            .serialize()
            .unwrap(),
        bytes
    );
    assert!(dynamic.to_message::<Duration>().is_err());
    assert!(DynamicMessage::from_message(Arc::new(DescriptorPool::default()), &timestamp).is_err());
}
