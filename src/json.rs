//! Proto3 JSON mapping.
//!
//! Official mapping for [`crate::DynamicMessage`], plus helpers used by
//! generated `to_json` / `from_json` so proto3 messages can encode and decode
//! JSON without allocating a `DynamicMessage`.

use crate::dynamic::{
    Cardinality, DescriptorPool, DynamicMessage, FieldDescriptor, FieldType, FieldValue,
    MapKeyValue, MessageDescriptor, Presence, Value, field_message_desc,
};
use crate::error::{ParseError, SerializeError};
use crate::string::{ProtoBytes, ProtoString};
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map as JsonMapInner, Number, Value as JsonInner};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

/// Parsed JSON value used by generated field-wise JSON.
pub type Json = JsonInner;
/// JSON object used by generated field-wise JSON.
pub type JsonMap = JsonMapInner<String, Json>;

/// Parse JSON, rejecting duplicate object keys (official proto3 JSON).
pub fn parse(s: &str) -> Result<Json, ParseError> {
    parse_json_no_dup(s)
}

/// Encode an `int32` / `sint32` / `sfixed32` as a JSON number.
pub fn int32(n: i32) -> Json {
    Json::Number(n.into())
}

/// Decode an `int32` from a JSON number or decimal string.
pub fn as_i32(v: &Json) -> Result<i32, ParseError> {
    json_as_i32(v)
}

/// Encode an `int64` / `sint64` / `sfixed64` as a JSON string (proto3 JSON).
pub fn int64(n: i64) -> Json {
    Json::String(n.to_string())
}

/// Decode an `int64` from a JSON number or decimal string.
pub fn as_i64(v: &Json) -> Result<i64, ParseError> {
    json_as_i64(v)
}

/// Encode a `uint32` / `fixed32` as a JSON number.
pub fn uint32(n: u32) -> Json {
    Json::Number(n.into())
}

/// Decode a `uint32` from a JSON number or decimal string.
pub fn as_u32(v: &Json) -> Result<u32, ParseError> {
    json_as_u32(v)
}

/// Encode a `uint64` / `fixed64` as a JSON string (proto3 JSON).
pub fn uint64(n: u64) -> Json {
    Json::String(n.to_string())
}

/// Decode a `uint64` from a JSON number or decimal string.
pub fn as_u64(v: &Json) -> Result<u64, ParseError> {
    json_as_u64(v)
}

/// Encode a `bool` as a JSON boolean.
pub fn boolean(b: bool) -> Json {
    Json::Bool(b)
}

/// Decode a JSON boolean.
pub fn as_bool(v: &Json) -> Result<bool, ParseError> {
    v.as_bool().ok_or_else(|| ParseError::new("expected bool"))
}

/// Encode a `float` as proto3 JSON (NaN / Infinity strings, else a number).
pub fn float(n: f32) -> Json {
    json_f64(n as f64)
}

/// Decode a `float` from a JSON number or NaN / Infinity string.
pub fn as_f32(v: &Json) -> Result<f32, ParseError> {
    json_as_f32(v)
}

/// Encode a `double` as proto3 JSON (NaN / Infinity strings, else a number).
pub fn double(n: f64) -> Json {
    json_f64(n)
}

/// Decode a `double` from a JSON number or NaN / Infinity string.
pub fn as_f64(v: &Json) -> Result<f64, ParseError> {
    json_as_f64(v)
}

/// Encode a string field as a JSON string.
pub fn string(s: impl AsRef<[u8]>) -> Json {
    Json::String(String::from_utf8_lossy(s.as_ref()).into_owned())
}

/// Decode a JSON string.
pub fn as_str(v: &Json) -> Result<&str, ParseError> {
    v.as_str().ok_or_else(|| ParseError::new("expected string"))
}

/// Encode a `bytes` field as proto3 JSON base64.
pub fn bytes(b: impl AsRef<[u8]>) -> Json {
    Json::String(b64_encode(b.as_ref()))
}

/// Decode a proto3 JSON base64 `bytes` field.
pub fn as_bytes(v: &Json) -> Result<Vec<u8>, ParseError> {
    b64_decode(
        v.as_str()
            .ok_or_else(|| ParseError::new("expected base64 string"))?,
    )
}

/// Encode a proto3 enum as its name, or as a number if the value is unknown.
pub fn enumeration(name: Option<&str>, n: i32) -> Json {
    match name {
        Some(name) => Json::String(name.to_string()),
        None => Json::Number(n.into()),
    }
}

/// Decode a proto3 enum from a JSON name string or number.
///
/// Unknown names return `Ok(None)` when `ignore` is set (same as DynamicMessage).
pub fn as_enum(
    v: &Json,
    ignore: bool,
    lookup: impl Fn(&str) -> Option<i32>,
) -> Result<Option<i32>, ParseError> {
    if let Some(s) = v.as_str() {
        if let Some(n) = lookup(s) {
            return Ok(Some(n));
        }
        if ignore {
            return Ok(None);
        }
        return Err(ParseError::owned(format!("unknown enum {s}")));
    }
    Ok(Some(json_as_i64(v)? as i32))
}

/// Parse a JSON object key as a proto3 `int32` / `sint32` / `sfixed32` map key.
pub fn map_key_i32(s: &str) -> Result<i32, ParseError> {
    s.parse().map_err(|_| ParseError::new("bad map key"))
}

/// Parse a JSON object key as a proto3 `int64` / `sint64` / `sfixed64` map key.
pub fn map_key_i64(s: &str) -> Result<i64, ParseError> {
    s.parse().map_err(|_| ParseError::new("bad map key"))
}

/// Parse a JSON object key as a proto3 `uint32` / `fixed32` map key.
pub fn map_key_u32(s: &str) -> Result<u32, ParseError> {
    s.parse().map_err(|_| ParseError::new("bad map key"))
}

/// Parse a JSON object key as a proto3 `uint64` / `fixed64` map key.
pub fn map_key_u64(s: &str) -> Result<u64, ParseError> {
    s.parse().map_err(|_| ParseError::new("bad map key"))
}

/// Parse a JSON object key as a proto3 `bool` map key (`true` / `false`).
pub fn map_key_bool(s: &str) -> Result<bool, ParseError> {
    s.parse().map_err(|_| ParseError::new("bad map key"))
}

/// Official proto3 JSON for `google.protobuf.Timestamp` (RFC3339 UTC string).
pub fn timestamp(seconds: i64, nanos: i32) -> Result<Json, SerializeError> {
    // RFC3339 range: 0001-01-01T00:00:00Z .. 9999-12-31T23:59:59Z
    if !(-62_135_596_800..=253_402_300_799).contains(&seconds) {
        return Err(SerializeError::new("timestamp out of range"));
    }
    if !(0..1_000_000_000).contains(&nanos) {
        return Err(SerializeError::new("timestamp nanos out of range"));
    }
    Ok(Json::String(format_timestamp(seconds, nanos)))
}

/// Parse official proto3 JSON `google.protobuf.Timestamp`.
pub fn as_timestamp(v: &Json) -> Result<(i64, i32), ParseError> {
    let s = v
        .as_str()
        .ok_or_else(|| ParseError::new("timestamp must be string"))?;
    parse_timestamp(s)
}

/// Official proto3 JSON for `google.protobuf.Duration` (`"1.500s"`).
pub fn duration(seconds: i64, nanos: i32) -> Result<Json, SerializeError> {
    if !(-315_576_000_000..=315_576_000_000).contains(&seconds) {
        return Err(SerializeError::new("duration out of range"));
    }
    if !(-999_999_999..=999_999_999).contains(&nanos) {
        return Err(SerializeError::new("duration nanos out of range"));
    }
    if seconds != 0 && nanos != 0 && (seconds < 0) != (nanos < 0) {
        return Err(SerializeError::new("duration nanos sign mismatch"));
    }
    if nanos == 0 {
        Ok(Json::String(format!("{seconds}s")))
    } else if seconds == 0 && nanos < 0 {
        Ok(Json::String(format!(
            "-0.{}s",
            frac_digits(nanos.unsigned_abs())
        )))
    } else {
        Ok(Json::String(format!(
            "{seconds}.{}s",
            frac_digits(nanos.unsigned_abs())
        )))
    }
}

/// Parse official proto3 JSON `google.protobuf.Duration`.
pub fn as_duration(v: &Json) -> Result<(i64, i32), ParseError> {
    let s = v
        .as_str()
        .ok_or_else(|| ParseError::new("duration must be string"))?
        .trim();
    parse_duration(s)
}

/// Official proto3 JSON for `google.protobuf.Empty` (`{}`).
pub fn empty() -> Json {
    Json::Object(JsonMap::new())
}

/// Parse official proto3 JSON `google.protobuf.Empty`.
///
/// Requires a JSON object. Unknown members are rejected unless `ignore`.
pub fn as_empty(v: &Json, ignore: bool) -> Result<(), ParseError> {
    let obj = v
        .as_object()
        .ok_or_else(|| ParseError::new("empty must be an object"))?;
    if let Some(key) = obj.keys().next() {
        if !ignore {
            return Err(ParseError::owned(format!("unknown json field {key}")));
        }
    }
    Ok(())
}

/// Encode official proto3 JSON for `google.protobuf.FieldMask`.
pub fn field_mask<I, S>(paths: I) -> Result<Json, SerializeError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<[u8]>,
{
    let mut out = Vec::new();
    for path in paths {
        let path = std::str::from_utf8(path.as_ref())
            .map_err(|_| SerializeError::new("field mask path is not UTF-8"))?;
        out.push(snake_to_camel_strict(path)?);
    }
    Ok(Json::String(out.join(",")))
}

/// Decode official proto3 JSON for `google.protobuf.FieldMask`.
pub fn as_field_mask(value: &Json) -> Result<Vec<String>, ParseError> {
    let value = value
        .as_str()
        .ok_or_else(|| ParseError::new("field mask must be string"))?;
    if value.is_empty() {
        return Ok(Vec::new());
    }
    value
        .split(',')
        .map(|path| {
            if path.is_empty() || path.contains('_') {
                Err(ParseError::new(
                    "field mask json path must be non-empty camelCase",
                ))
            } else {
                Ok(camel_to_snake(path))
            }
        })
        .collect()
}

pub(crate) fn encode(msg: &DynamicMessage) -> Result<String, SerializeError> {
    Ok(encode_value(msg)?.to_string())
}

pub(crate) fn decode(
    desc: Arc<MessageDescriptor>,
    json: &str,
    ignore_unknown: bool,
    pool: Option<Arc<DescriptorPool>>,
) -> Result<DynamicMessage, ParseError> {
    // Well-known types have custom JSON shapes. Empty uses the ordinary
    // representation inside Any, so it isn't included in is_wkt.
    if desc.full_name == "google.protobuf.Empty" || is_wkt(&desc.full_name) {
        return decode_message(desc, &parse_json_no_dup(json)?, ignore_unknown, pool);
    }
    let mut msg = DynamicMessage::new(desc.clone());
    // An empty object has no names to resolve or values to stream.
    if json != "{}" {
        let mut de = serde_json::Deserializer::from_str(json);
        de.deserialize_map(RootMessage {
            desc: &desc,
            msg: &mut msg,
            ignore_unknown,
            pool: pool.as_ref(),
        })
        .map_err(|_| ParseError::new("invalid json"))??;
        de.end()
            .map_err(|_| ParseError::new("trailing json data"))?;
    }
    if let Some(p) = pool {
        msg.set_pool(p);
    }
    Ok(msg)
}

// Track resolved field numbers even if the value isn't stored, and
// ignored names after unescaping. A single entry needs no set allocation.
#[derive(Default)]
struct SeenFields<T> {
    first: Option<T>,
    rest: BTreeSet<T>,
}

impl<T: Ord> SeenFields<T> {
    fn insert(&mut self, key: T) -> bool {
        if let Some(first) = &self.first {
            first != &key && self.rest.insert(key)
        } else {
            self.first = Some(key);
            true
        }
    }
}

// serde_json can lend us unescaped names. It reuses the scratch buffer
// for escaped names. Only own keys when inserting into a JSON object.
struct FieldName;

impl<'de> de::DeserializeSeed<'de> for FieldName {
    type Value = Cow<'de, str>;

    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Self::Value, D::Error> {
        de.deserialize_str(self)
    }
}

impl<'de> Visitor<'de> for FieldName {
    type Value = Cow<'de, str>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON field name")
    }

    fn visit_borrowed_str<E>(self, name: &'de str) -> Result<Self::Value, E> {
        Ok(Cow::Borrowed(name))
    }

    fn visit_str<E>(self, name: &str) -> Result<Self::Value, E> {
        Ok(Cow::Owned(name.to_owned()))
    }
}

struct RootMessage<'a> {
    desc: &'a MessageDescriptor,
    msg: &'a mut DynamicMessage,
    ignore_unknown: bool,
    pool: Option<&'a Arc<DescriptorPool>>,
}

impl<'de> Visitor<'de> for RootMessage<'_> {
    type Value = Result<(), ParseError>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON message object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let Some(first) = map.next_key_seed(FieldName)? else {
            return Ok(Ok(()));
        };
        if first == NUMBER_MARKER {
            return Ok(Err(ParseError::new("expected a message, found a number")));
        }
        let mut next = Some(first);
        let mut seen = SeenFields::default();
        let mut ignored = SeenFields::default();
        let mut oneofs = JsonMap::new();
        let mut pending = None;
        let mut decode = |field: &FieldDescriptor, value: &Json| {
            decode_into(
                self.msg,
                field,
                value,
                self.ignore_unknown,
                self.pool.cloned(),
            )
        };
        while let Some(key) = next {
            // Resolve early only when we may skip materializing a value.
            let resolved = if self.ignore_unknown {
                let Some(field) = self.desc.field_by_name(&key) else {
                    if !ignored.insert(key) {
                        return Ok(Err(ParseError::new("duplicate json field")));
                    }
                    map.next_value::<IgnoredJson>()?;
                    next = map.next_key_seed(FieldName)?;
                    continue;
                };
                Some(field)
            } else {
                None
            };
            let JsonNoDup(value) = map.next_value()?;
            next = map.next_key_seed(FieldName)?;
            // Fail on repeated names before constructing child messages.
            if next.as_ref().is_some_and(|k| *k == key) {
                return Ok(Err(ParseError::new("duplicate json key")));
            }
            let Some(field) = resolved.or_else(|| self.desc.field_by_name(&key)) else {
                return Ok(Err(ParseError::new("unknown json field")));
            };
            if !seen.insert(field.number) {
                return Ok(Err(ParseError::new("duplicate json field")));
            }
            // Delay at most one child until the next known name passes
            // the same check. Different spellings can resolve to one field.
            if let Some((prev, child)) = pending.take() {
                if let Err(e) = decode(prev, &child) {
                    return Ok(Err(e));
                }
            }
            // Only oneof members can interact. Preserve their map order.
            if field.oneof_index.is_some() {
                oneofs.insert(key.into_owned(), value);
            } else if value.is_object() && next.is_some() {
                pending = Some((field, value));
            } else if let Err(e) = decode(field, &value) {
                return Ok(Err(e));
            }
        }
        if let Some((field, child)) = pending {
            if let Err(e) = decode(field, &child) {
                return Ok(Err(e));
            }
        }
        for (key, value) in &oneofs {
            let field = self
                .desc
                .field_by_name(key)
                .ok_or_else(|| de::Error::custom("unknown oneof field"))?;
            if let Err(e) = decode(field, value) {
                return Ok(Err(e));
            }
        }
        Ok(Ok(()))
    }
}

const NUMBER_MARKER: &str = "$serde_json::private::Number";

fn parse_json_no_dup(s: &str) -> Result<Json, ParseError> {
    if s == "{}" {
        return Ok(Json::Object(JsonMap::new()));
    }
    let mut de = serde_json::Deserializer::from_str(s);
    let v = JsonNoDup::deserialize(&mut de).map_err(|_| ParseError::new("invalid json"))?;
    de.end()
        .map_err(|_| ParseError::new("trailing json data"))?;
    Ok(v.0)
}

// serde's IgnoredAny can skip duplicate names and malformed escapes. Use
// the ordinary deserializer at every depth, retaining only names per object.
struct IgnoredJson;

impl<'de> Deserialize<'de> for IgnoredJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Self)
    }
}

impl<'de> Visitor<'de> for IgnoredJson {
    type Value = Self;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("json value")
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        while seq.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
        let mut keys = SeenFields::default();
        while let Some(key) = map.next_key_seed(FieldName)? {
            if keys.first.is_none() && key == NUMBER_MARKER {
                read_number(&mut map)?;
                return Ok(self);
            }
            if !keys.insert(key) {
                return Err(de::Error::custom("duplicate json key"));
            }
            map.next_value::<Self>()?;
        }
        Ok(self)
    }
}

// serde_json represents arbitrary-precision numbers as a single map entry.
fn read_number<'de, A: MapAccess<'de>>(map: &mut A) -> Result<Number, A::Error> {
    let n: String = map.next_value()?;
    n.parse().map_err(de::Error::custom)
}

struct JsonNoDup(Json);

impl<'de> Deserialize<'de> for JsonNoDup {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_any(JsonNoDupVisitor)
            .map(JsonNoDup)
    }
}

struct JsonNoDupVisitor;

impl<'de> Visitor<'de> for JsonNoDupVisitor {
    type Value = Json;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("json value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
        Ok(Json::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
        Ok(Json::Number(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
        Ok(Json::Number(v.into()))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
        Ok(Number::from_f64(v).map(Json::Number).unwrap_or(Json::Null))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Json, E> {
        Ok(Json::String(v.to_string()))
    }
    fn visit_string<E>(self, v: String) -> Result<Json, E> {
        Ok(Json::String(v))
    }
    fn visit_none<E>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }
    fn visit_unit<E>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut arr = Vec::new();
        while let Some(JsonNoDup(v)) = seq.next_element()? {
            arr.push(v);
        }
        Ok(Json::Array(arr))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut obj = JsonMap::new();
        while let Some(key) = map.next_key_seed(FieldName)? {
            if obj.is_empty() && key == NUMBER_MARKER {
                return read_number(&mut map).map(Json::Number);
            }
            let key = key.into_owned();
            let JsonNoDup(v) = map.next_value()?;
            // A duplicate discards the whole object, so we can replace it.
            if obj.insert(key, v).is_some() {
                return Err(de::Error::custom("duplicate json key"));
            }
        }
        Ok(Json::Object(obj))
    }
}

fn encode_value(msg: &DynamicMessage) -> Result<Json, SerializeError> {
    match msg.descriptor().full_name.as_str() {
        "google.protobuf.Timestamp" => return encode_timestamp(msg),
        "google.protobuf.Duration" => return encode_duration(msg),
        "google.protobuf.BoolValue"
        | "google.protobuf.Int32Value"
        | "google.protobuf.Int64Value"
        | "google.protobuf.UInt32Value"
        | "google.protobuf.UInt64Value"
        | "google.protobuf.FloatValue"
        | "google.protobuf.DoubleValue"
        | "google.protobuf.StringValue"
        | "google.protobuf.BytesValue" => {
            return encode_wrapper(msg);
        }
        "google.protobuf.Empty" => return Ok(Json::Object(JsonMap::new())),
        "google.protobuf.Struct" => return encode_struct(msg),
        "google.protobuf.Value" => return encode_proto_value(msg),
        "google.protobuf.ListValue" => return encode_list_value(msg),
        "google.protobuf.FieldMask" => return encode_field_mask(msg),
        "google.protobuf.Any" => return encode_any(msg),
        _ => {}
    }
    let mut map = JsonMap::new();
    for (num, fv) in msg.raw_fields() {
        let Some(field) = msg.descriptor().field(*num) else {
            continue;
        };
        if let Some(json) = encode_field(field, fv)? {
            let key = field
                .extension_name
                .as_ref()
                .map(|n| format!("[{n}]"))
                .unwrap_or_else(|| field.json_name.clone());
            map.insert(key, json);
        }
    }
    Ok(Json::Object(map))
}

fn encode_field(field: &FieldDescriptor, fv: &FieldValue) -> Result<Option<Json>, SerializeError> {
    Ok(match fv {
        FieldValue::Singular(v) => {
            if field.presence == Presence::Implicit && v.is_implicit_default() {
                None
            } else {
                Some(encode_leaf(field, v)?)
            }
        }
        FieldValue::Repeated(items) => {
            if items.is_empty() {
                None
            } else {
                let arr: Result<Vec<_>, _> = items.iter().map(|v| encode_leaf(field, v)).collect();
                Some(Json::Array(arr?))
            }
        }
        FieldValue::Map(items) => {
            if items.is_empty() {
                None
            } else {
                let mut obj = JsonMap::new();
                for (k, v) in items {
                    obj.insert(map_key_json(k), encode_leaf(field, v)?);
                }
                Some(Json::Object(obj))
            }
        }
    })
}

fn encode_leaf(field: &FieldDescriptor, v: &Value) -> Result<Json, SerializeError> {
    Ok(match v {
        Value::Double(n) => json_f64(*n),
        Value::Float(n) => json_f64(*n as f64),
        Value::Int32(n) => Json::Number((*n).into()),
        Value::Int64(n) => Json::String(n.to_string()),
        Value::Uint32(n) => Json::Number((*n).into()),
        Value::Uint64(n) => Json::String(n.to_string()),
        Value::Bool(b) => Json::Bool(*b),
        Value::String(s) => Json::String(
            s.to_str()
                .map(str::to_string)
                .unwrap_or_else(|_| String::from_utf8_lossy(s.as_bytes()).into_owned()),
        ),
        Value::Bytes(b) => Json::String(b64_encode(b.as_bytes())),
        Value::Enum(n) => {
            if field
                .enum_ty
                .as_ref()
                .map(|e| e.full_name.as_str())
                .or(field.type_name.as_deref())
                .is_some_and(|n| n.trim_start_matches('.') == "google.protobuf.NullValue")
            {
                Json::Null
            } else if let Some(en) = &field.enum_ty {
                if let Some(name) = en.values.get(n) {
                    Json::String(name.clone())
                } else {
                    Json::Number((*n).into())
                }
            } else {
                Json::Number((*n).into())
            }
        }
        Value::Message(m) => encode_value(m)?,
    })
}

fn json_f64(n: f64) -> Json {
    if n.is_nan() {
        Json::String("NaN".into())
    } else if n.is_infinite() {
        Json::String(if n.is_sign_positive() {
            "Infinity".into()
        } else {
            "-Infinity".into()
        })
    } else {
        Number::from_f64(n)
            .map(Json::Number)
            .unwrap_or(Json::String(n.to_string()))
    }
}

fn map_key_json(k: &MapKeyValue) -> String {
    match k {
        MapKeyValue::I32(n) => n.to_string(),
        MapKeyValue::I64(n) => n.to_string(),
        MapKeyValue::U32(n) => n.to_string(),
        MapKeyValue::U64(n) => n.to_string(),
        MapKeyValue::Bool(b) => b.to_string(),
        MapKeyValue::String(s) => s
            .to_str()
            .map(str::to_string)
            .unwrap_or_else(|_| String::from_utf8_lossy(s.as_bytes()).into_owned()),
    }
}

fn decode_message(
    desc: Arc<MessageDescriptor>,
    v: &Json,
    ignore_unknown: bool,
    pool: Option<Arc<DescriptorPool>>,
) -> Result<DynamicMessage, ParseError> {
    match desc.full_name.as_str() {
        "google.protobuf.Timestamp" => return decode_timestamp(desc, v),
        "google.protobuf.Duration" => return decode_duration(desc, v),
        "google.protobuf.BoolValue"
        | "google.protobuf.Int32Value"
        | "google.protobuf.Int64Value"
        | "google.protobuf.UInt32Value"
        | "google.protobuf.UInt64Value"
        | "google.protobuf.FloatValue"
        | "google.protobuf.DoubleValue"
        | "google.protobuf.StringValue"
        | "google.protobuf.BytesValue" => return decode_wrapper(desc, v),
        "google.protobuf.Empty" => return Ok(DynamicMessage::new(desc)),
        "google.protobuf.Struct" => return decode_struct(desc, v, pool),
        "google.protobuf.Value" => return decode_proto_value(desc, v, pool),
        "google.protobuf.ListValue" => return decode_list_value(desc, v, pool),
        "google.protobuf.FieldMask" => return decode_field_mask(desc, v),
        "google.protobuf.Any" => return decode_any(desc, v, pool),
        _ => {}
    }
    let obj = v
        .as_object()
        .ok_or_else(|| ParseError::new("json message must be an object"))?;
    let mut msg = DynamicMessage::new(desc.clone());
    if let Some(p) = pool.clone() {
        msg.set_pool(p);
    }
    let mut seen = SeenFields::default();
    for (key, val) in obj {
        let Some(field) = desc.field_by_name(key) else {
            if ignore_unknown {
                continue;
            }
            return Err(ParseError::new("unknown json field"));
        };
        if !seen.insert(field.number) {
            return Err(ParseError::new("duplicate json field"));
        }
        decode_into(&mut msg, field, val, ignore_unknown, pool.clone())?;
    }
    Ok(msg)
}

fn decode_into(
    msg: &mut DynamicMessage,
    field: &FieldDescriptor,
    val: &Json,
    ignore_unknown: bool,
    pool: Option<Arc<DescriptorPool>>,
) -> Result<(), ParseError> {
    if val.is_null() {
        if field.field_type == FieldType::Enum
            && field
                .enum_ty
                .as_ref()
                .map(|e| e.full_name.as_str())
                .or(field.type_name.as_deref())
                .is_some_and(|n| n.trim_start_matches('.') == "google.protobuf.NullValue")
        {
            msg.set(field.number, Value::Enum(0));
            return Ok(());
        }
        if field.field_type == FieldType::Message
            && field
                .message
                .as_ref()
                .map(|m| m.full_name.as_str())
                .or(field.type_name.as_deref())
                .is_some_and(|n| n.trim_start_matches('.') == "google.protobuf.Value")
        {
            let mut inner = DynamicMessage::new(
                field_message_desc(field, pool.as_ref())
                    .map_err(|_| ParseError::new("unresolved Value"))?,
            );
            inner.set(1, Value::Enum(0));
            msg.set(field.number, Value::Message(inner));
            return Ok(());
        }
        return Ok(());
    }
    if field.cardinality != Cardinality::Repeated && !field.is_map {
        if let Some(idx) = field.oneof_index {
            if let Some(members) = msg.descriptor().oneofs.get(idx as usize) {
                for n in members {
                    if *n != field.number && msg.has(*n) {
                        return Err(ParseError::new("duplicate oneof member"));
                    }
                }
            }
        }
    }
    if field.is_map {
        let obj = val
            .as_object()
            .ok_or_else(|| ParseError::new("json map must be an object"))?;
        let entry = field_message_desc(field, pool.as_ref())
            .map_err(|_| ParseError::new("map missing entry"))?;
        let kf = entry
            .field(1)
            .ok_or_else(|| ParseError::new("map missing key"))?;
        let vf = entry
            .field(2)
            .ok_or_else(|| ParseError::new("map missing value"))?;
        for (k, v) in obj {
            let key = parse_map_key(kf.field_type, k)?;
            match decode_leaf(vf, v, ignore_unknown, pool.clone())? {
                Some(value) => msg.insert_map(field.number, key, value),
                None => continue,
            }
        }
        return Ok(());
    }
    if field.cardinality == Cardinality::Repeated {
        let arr = val
            .as_array()
            .ok_or_else(|| ParseError::new("json repeated must be an array"))?;
        for item in arr {
            match decode_leaf(field, item, ignore_unknown, pool.clone())? {
                Some(v) => msg.push(field.number, v),
                None => continue,
            }
        }
        return Ok(());
    }
    if let Some(v) = decode_leaf(field, val, ignore_unknown, pool)? {
        msg.set(field.number, v);
    }
    Ok(())
}

fn decode_leaf(
    field: &FieldDescriptor,
    val: &Json,
    ignore_unknown: bool,
    pool: Option<Arc<DescriptorPool>>,
) -> Result<Option<Value>, ParseError> {
    Ok(Some(match field.field_type {
        FieldType::Double => Value::Double(json_as_f64(val)?),
        FieldType::Float => Value::Float(json_as_f32(val)?),
        FieldType::Int32 | FieldType::Sint32 | FieldType::Sfixed32 => {
            Value::Int32(json_as_i32(val)?)
        }
        FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => {
            Value::Int64(json_as_i64(val)?)
        }
        FieldType::Uint32 | FieldType::Fixed32 => Value::Uint32(json_as_u32(val)?),
        FieldType::Uint64 | FieldType::Fixed64 => Value::Uint64(json_as_u64(val)?),
        FieldType::Bool => Value::Bool(
            val.as_bool()
                .ok_or_else(|| ParseError::new("expected bool"))?,
        ),
        FieldType::String => Value::String(ProtoString::from(
            val.as_str()
                .ok_or_else(|| ParseError::new("expected string"))?,
        )),
        FieldType::Bytes => Value::Bytes(ProtoBytes::from(
            b64_decode(
                val.as_str()
                    .ok_or_else(|| ParseError::new("expected base64 string"))?,
            )?
            .as_slice(),
        )),
        FieldType::Enum => {
            let Some(n) = parse_enum(field, val, ignore_unknown, pool.as_ref())? else {
                return Ok(None);
            };
            Value::Enum(n)
        }
        FieldType::Message | FieldType::Group => {
            // Pool descriptors contain the resolved map and enum metadata;
            // embedded descriptors can still be first-pass snapshots.
            let desc = field_message_desc(field, pool.as_ref())?;
            Value::Message(decode_message(desc, val, ignore_unknown, pool)?)
        }
    }))
}

fn parse_enum(
    field: &FieldDescriptor,
    val: &Json,
    ignore_unknown: bool,
    pool: Option<&Arc<DescriptorPool>>,
) -> Result<Option<i32>, ParseError> {
    if let Some(s) = val.as_str() {
        let en = field.enum_ty.clone().or_else(|| {
            field
                .type_name
                .as_deref()
                .and_then(|tn| pool.and_then(|p| p.get_enum(tn.trim_start_matches('.'))))
        });
        if let Some(en) = en {
            if let Some(n) = en.names.get(s) {
                return Ok(Some(*n));
            }
            if ignore_unknown {
                return Ok(None);
            }
            return Err(ParseError::owned(format!("unknown enum {s}")));
        }
        if ignore_unknown {
            return Ok(None);
        }
        return Err(ParseError::owned(format!("unknown enum {s}")));
    }
    Ok(Some(json_as_i64(val)? as i32))
}

fn parse_map_key(ty: FieldType, s: &str) -> Result<MapKeyValue, ParseError> {
    Ok(match ty {
        FieldType::Int32 | FieldType::Sint32 | FieldType::Sfixed32 => {
            MapKeyValue::I32(s.parse().map_err(|_| ParseError::new("bad map key"))?)
        }
        FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => {
            MapKeyValue::I64(s.parse().map_err(|_| ParseError::new("bad map key"))?)
        }
        FieldType::Uint32 | FieldType::Fixed32 => {
            MapKeyValue::U32(s.parse().map_err(|_| ParseError::new("bad map key"))?)
        }
        FieldType::Uint64 | FieldType::Fixed64 => {
            MapKeyValue::U64(s.parse().map_err(|_| ParseError::new("bad map key"))?)
        }
        FieldType::Bool => {
            MapKeyValue::Bool(s.parse().map_err(|_| ParseError::new("bad map key"))?)
        }
        FieldType::String => MapKeyValue::String(ProtoString::from(s)),
        _ => return Err(ParseError::new("invalid map key type")),
    })
}

fn parse_json_f64(s: &str) -> Result<f64, ParseError> {
    // In Protobuf JSON, special values ("NaN", "Infinity", "-Infinity") are
    // handled explicitly. Any other strings containing non-numeric identifiers
    // (such as "nan", "inf", "+Infinity", or hex forms) are invalid.
    if s.bytes().any(|b| matches!(b, b'i' | b'I' | b'n' | b'N')) {
        return Err(ParseError::new("bad float"));
    }
    let f = s.parse::<f64>().map_err(|_| ParseError::new("bad float"))?;
    if !f.is_finite() {
        return Err(ParseError::new("float overflow"));
    }
    Ok(f)
}

fn json_as_f32(v: &Json) -> Result<f32, ParseError> {
    let f = json_as_f64(v)?;
    if f.is_finite() && f.abs() > f32::MAX as f64 {
        return Err(ParseError::new("float out of range"));
    }
    Ok(f as f32)
}

fn json_as_f64(v: &Json) -> Result<f64, ParseError> {
    match v {
        Json::Number(n) => parse_json_f64(&n.to_string()),
        Json::String(s) => match s.as_str() {
            "NaN" => Ok(f64::NAN),
            "Infinity" => Ok(f64::INFINITY),
            "-Infinity" => Ok(f64::NEG_INFINITY),
            other => parse_json_f64(other),
        },
        _ => Err(ParseError::new("expected number")),
    }
}

fn json_as_i64(v: &Json) -> Result<i64, ParseError> {
    match v {
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i);
            }
            if let Some(u) = n.as_u64() {
                return i64::try_from(u).map_err(|_| ParseError::new("int out of range"));
            }
            let f = n.as_f64().ok_or_else(|| ParseError::new("bad int"))?;
            if f.is_finite() && f.abs() > ((1u64 << 53) as f64) {
                return Err(ParseError::new("int out of range"));
            }
            float_as_int(f)
        }
        Json::String(s) => {
            if let Ok(i) = s.parse::<i64>() {
                return Ok(i);
            }
            if !(s.contains('e') || s.contains('E') || s.contains('.')) {
                return Err(ParseError::new("bad int string"));
            }
            let f: f64 = s.parse().map_err(|_| ParseError::new("bad int string"))?;
            if f.is_finite() && f.abs() > ((1u64 << 53) as f64) {
                return Err(ParseError::new("int out of range"));
            }
            float_as_int(f)
        }
        _ => Err(ParseError::new("expected int")),
    }
}

fn float_as_int(f: f64) -> Result<i64, ParseError> {
    if !f.is_finite() || f.fract() != 0.0 {
        return Err(ParseError::new("non-integer"));
    }
    if f < i64::MIN as f64 || f > i64::MAX as f64 {
        return Err(ParseError::new("int out of range"));
    }
    Ok(f as i64)
}

fn json_as_i32(v: &Json) -> Result<i32, ParseError> {
    i32::try_from(json_as_i64(v)?).map_err(|_| ParseError::new("int32 out of range"))
}

fn json_as_u64(v: &Json) -> Result<u64, ParseError> {
    match v {
        Json::Number(n) => {
            if let Some(u) = n.as_u64() {
                return Ok(u);
            }
            if let Some(i) = n.as_i64() {
                return u64::try_from(i).map_err(|_| ParseError::new("uint out of range"));
            }
            let f = n.as_f64().ok_or_else(|| ParseError::new("bad uint"))?;
            let i = float_as_int(f)?;
            u64::try_from(i).map_err(|_| ParseError::new("uint out of range"))
        }
        Json::String(s) => {
            if let Ok(u) = s.parse::<u64>() {
                return Ok(u);
            }
            let i = float_as_int(s.parse().map_err(|_| ParseError::new("bad uint string"))?)?;
            u64::try_from(i).map_err(|_| ParseError::new("uint out of range"))
        }
        _ => Err(ParseError::new("expected uint")),
    }
}

fn json_as_u32(v: &Json) -> Result<u32, ParseError> {
    u32::try_from(json_as_u64(v)?).map_err(|_| ParseError::new("uint32 out of range"))
}

fn encode_wrapper(msg: &DynamicMessage) -> Result<Json, SerializeError> {
    match msg.get_singular(1) {
        Some(v) => {
            let dummy = FieldDescriptor::new(
                "value",
                1,
                wrapper_type(msg),
                Cardinality::Optional,
                Presence::Implicit,
            );
            encode_leaf(&dummy, v)
        }
        None => Ok(match msg.descriptor().full_name.as_str() {
            "google.protobuf.BoolValue" => Json::Bool(false),
            "google.protobuf.StringValue" => Json::String(String::new()),
            "google.protobuf.BytesValue" => Json::String(String::new()),
            "google.protobuf.Int64Value" | "google.protobuf.UInt64Value" => {
                Json::String("0".into())
            }
            _ => Json::Number(0.into()),
        }),
    }
}

fn wrapper_type(msg: &DynamicMessage) -> FieldType {
    match msg.descriptor().full_name.as_str() {
        "google.protobuf.BoolValue" => FieldType::Bool,
        "google.protobuf.Int32Value" => FieldType::Int32,
        "google.protobuf.Int64Value" => FieldType::Int64,
        "google.protobuf.UInt32Value" => FieldType::Uint32,
        "google.protobuf.UInt64Value" => FieldType::Uint64,
        "google.protobuf.FloatValue" => FieldType::Float,
        "google.protobuf.DoubleValue" => FieldType::Double,
        "google.protobuf.StringValue" => FieldType::String,
        "google.protobuf.BytesValue" => FieldType::Bytes,
        _ => FieldType::Int32,
    }
}

fn decode_wrapper(desc: Arc<MessageDescriptor>, v: &Json) -> Result<DynamicMessage, ParseError> {
    let mut msg = DynamicMessage::new(desc.clone());
    let ty = match desc.full_name.as_str() {
        "google.protobuf.BoolValue" => FieldType::Bool,
        "google.protobuf.Int32Value" => FieldType::Int32,
        "google.protobuf.Int64Value" => FieldType::Int64,
        "google.protobuf.UInt32Value" => FieldType::Uint32,
        "google.protobuf.UInt64Value" => FieldType::Uint64,
        "google.protobuf.FloatValue" => FieldType::Float,
        "google.protobuf.DoubleValue" => FieldType::Double,
        "google.protobuf.StringValue" => FieldType::String,
        "google.protobuf.BytesValue" => FieldType::Bytes,
        _ => FieldType::Int32,
    };
    let field = FieldDescriptor::new("value", 1, ty, Cardinality::Optional, Presence::Implicit);
    msg.set(
        1,
        decode_leaf(&field, v, false, None)?.ok_or_else(|| ParseError::new("wrapper"))?,
    );
    Ok(msg)
}

fn encode_timestamp(msg: &DynamicMessage) -> Result<Json, SerializeError> {
    let seconds = match msg.get_singular(1) {
        Some(Value::Int64(s)) => *s,
        _ => 0,
    };
    let nanos = match msg.get_singular(2) {
        Some(Value::Int32(n)) => *n,
        _ => 0,
    };
    timestamp(seconds, nanos)
}

fn decode_timestamp(desc: Arc<MessageDescriptor>, v: &Json) -> Result<DynamicMessage, ParseError> {
    let (seconds, nanos) = as_timestamp(v)?;
    let mut msg = DynamicMessage::new(desc);
    if seconds != 0 {
        msg.set(1, Value::Int64(seconds));
    }
    if nanos != 0 {
        msg.set(2, Value::Int32(nanos));
    }
    Ok(msg)
}

fn format_timestamp(seconds: i64, nanos: i32) -> String {
    // RFC3339-ish UTC. Good enough for round-trip of whole seconds; nanos appended.
    let days = seconds.div_euclid(86400);
    let rem = seconds.rem_euclid(86400) as u32;
    let (y, m, d) = civil_from_days(days + 719468); // 1970-01-01 = 719468
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    if nanos == 0 {
        format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
    } else {
        format!(
            "{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{}Z",
            frac_digits(nanos.unsigned_abs())
        )
    }
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    // Howard Hinnant civil_from_days
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

fn parse_timestamp(s: &str) -> Result<(i64, i32), ParseError> {
    let s = s.trim();
    let (core, offset_secs) = if let Some(body) = s.strip_suffix('Z') {
        (body, 0i64)
    } else if let Some(i) = s.rfind(['+', '-']) {
        if i < 10 {
            return Err(ParseError::new("timestamp must be RFC3339"));
        }
        let (body, off) = s.split_at(i);
        let sign = if off.starts_with('-') { -1i64 } else { 1 };
        let off = off.trim_start_matches(['+', '-']);
        let (oh, om) = off
            .split_once(':')
            .ok_or_else(|| ParseError::new("bad timestamp offset"))?;
        let oh: i64 = oh.parse().map_err(|_| ParseError::new("bad offset"))?;
        let om: i64 = om.parse().map_err(|_| ParseError::new("bad offset"))?;
        let offset_secs = oh
            .checked_mul(3600)
            .and_then(|h| h.checked_add(om.checked_mul(60)?))
            .and_then(|o| o.checked_mul(sign))
            .ok_or_else(|| ParseError::new("bad offset"))?;
        (body, offset_secs)
    } else {
        return Err(ParseError::new("timestamp must be RFC3339"));
    };
    let (main, frac) = match core.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (core, None),
    };
    let parts: Vec<&str> = main.split('T').collect();
    if parts.len() != 2 {
        return Err(ParseError::new("bad timestamp"));
    }
    let date: Vec<&str> = parts[0].split('-').collect();
    let time: Vec<&str> = parts[1].split(':').collect();
    if date.len() != 3 || time.len() != 3 {
        return Err(ParseError::new("bad timestamp"));
    }
    let y: i32 = date[0].parse().map_err(|_| ParseError::new("bad year"))?;
    let m: u32 = date[1].parse().map_err(|_| ParseError::new("bad month"))?;
    let d: u32 = date[2].parse().map_err(|_| ParseError::new("bad day"))?;
    let hh: u32 = time[0].parse().map_err(|_| ParseError::new("bad hour"))?;
    let mm: u32 = time[1].parse().map_err(|_| ParseError::new("bad minute"))?;
    let ss: u32 = time[2].parse().map_err(|_| ParseError::new("bad second"))?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return Err(ParseError::new("timestamp field out of range"));
    }
    let mut nanos = 0i32;
    if let Some(f) = frac {
        let digits: String = f.chars().take_while(|c| c.is_ascii_digit()).collect();
        let mut buf = digits;
        buf.truncate(9);
        while buf.len() < 9 {
            buf.push('0');
        }
        nanos = buf.parse().map_err(|_| ParseError::new("bad nanos"))?;
    }
    let days = days_from_civil(y, m, d) - 719468;
    let seconds = days
        .checked_mul(86400)
        .and_then(|s| s.checked_add((hh as i64) * 3600 + (mm as i64) * 60 + ss as i64))
        .and_then(|s| s.checked_sub(offset_secs))
        .ok_or_else(|| ParseError::new("timestamp out of range"))?;
    if !(-62_135_596_800..=253_402_300_799).contains(&seconds) {
        return Err(ParseError::new("timestamp out of range"));
    }
    if !(0..1_000_000_000).contains(&nanos) {
        return Err(ParseError::new("timestamp nanos out of range"));
    }
    Ok((seconds, nanos))
}

fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    // Widen before decrementing: `y - 1` overflows i32 at `i32::MIN`.
    let y = y as i64;
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64
}

fn encode_duration(msg: &DynamicMessage) -> Result<Json, SerializeError> {
    let seconds = match msg.get_singular(1) {
        Some(Value::Int64(s)) => *s,
        _ => 0,
    };
    let nanos = match msg.get_singular(2) {
        Some(Value::Int32(n)) => *n,
        _ => 0,
    };
    duration(seconds, nanos)
}

fn frac_digits(nanos: u32) -> String {
    let s = format!("{nanos:09}");
    if s.ends_with("000000") {
        s[..3].to_string()
    } else if s.ends_with("000") {
        s[..6].to_string()
    } else {
        s
    }
}

fn parse_duration(s: &str) -> Result<(i64, i32), ParseError> {
    let s = s
        .strip_suffix('s')
        .ok_or_else(|| ParseError::new("duration must end with s"))?;
    let neg = s.starts_with('-');
    let (sec, nanos) = if let Some((a, b)) = s.split_once('.') {
        let sec: i64 = a.parse().map_err(|_| ParseError::new("bad duration"))?;
        // Truncate by chars, not bytes: attacker-controlled fractions may
        // contain multibyte code points and `String::truncate` panics when
        // the cut is not a char boundary.
        let mut frac: String = b.chars().take(9).collect();
        while frac.len() < 9 {
            frac.push('0');
        }
        let mut nanos: i32 = frac.parse().map_err(|_| ParseError::new("bad duration"))?;
        if neg {
            nanos = -nanos;
        }
        (sec, nanos)
    } else {
        (s.parse().map_err(|_| ParseError::new("bad duration"))?, 0)
    };
    if !(-315_576_000_000..=315_576_000_000).contains(&sec)
        || !(-999_999_999..=999_999_999).contains(&nanos)
    {
        return Err(ParseError::new("duration out of range"));
    }
    Ok((sec, nanos))
}

fn decode_duration(desc: Arc<MessageDescriptor>, v: &Json) -> Result<DynamicMessage, ParseError> {
    let (sec, nanos) = as_duration(v)?;
    let mut msg = DynamicMessage::new(desc);
    if sec != 0 {
        msg.set(1, Value::Int64(sec));
    }
    if nanos != 0 {
        msg.set(2, Value::Int32(nanos));
    }
    Ok(msg)
}

fn encode_struct(msg: &DynamicMessage) -> Result<Json, SerializeError> {
    let mut obj = JsonMap::new();
    if let Some(map) = msg.get_map(1) {
        for (k, v) in map {
            if let (MapKeyValue::String(name), Value::Message(inner)) = (k, v) {
                obj.insert(
                    name.to_str().map(str::to_string).unwrap_or_default(),
                    encode_value(inner)?,
                );
            }
        }
    }
    Ok(Json::Object(obj))
}

fn decode_struct(
    desc: Arc<MessageDescriptor>,
    v: &Json,
    pool: Option<Arc<DescriptorPool>>,
) -> Result<DynamicMessage, ParseError> {
    let obj = v
        .as_object()
        .ok_or_else(|| ParseError::new("struct must be object"))?;
    let mut msg = DynamicMessage::new(desc.clone());
    let value_desc = desc
        .field(1)
        .and_then(|f| f.message.as_ref())
        .and_then(|entry| entry.field(2))
        .and_then(|vf| vf.message.clone())
        .or_else(|| {
            pool.as_ref()
                .and_then(|p| p.get_message("google.protobuf.Value"))
        });
    if let Some(vd) = value_desc {
        for (k, val) in obj {
            let inner = decode_message(vd.clone(), val, true, pool.clone())?;
            msg.insert_map(
                1,
                MapKeyValue::String(ProtoString::from(k.as_str())),
                Value::Message(inner),
            );
        }
    }
    Ok(msg)
}

fn encode_proto_value(msg: &DynamicMessage) -> Result<Json, SerializeError> {
    match msg.get_singular(1) {
        Some(Value::Int32(0) | Value::Enum(0)) => return Ok(Json::Null),
        Some(Value::Int32(_)) | Some(Value::Enum(_)) => return Ok(Json::Null),
        _ => {}
    }
    if let Some(Value::Double(n)) = msg.get_singular(2) {
        if !n.is_finite() {
            return Err(SerializeError::new("Value NaN/Inf"));
        }
        return Ok(json_f64(*n));
    }
    if let Some(Value::String(s)) = msg.get_singular(3) {
        return Ok(Json::String(s.to_str().unwrap_or("").to_string()));
    }
    if let Some(Value::Bool(b)) = msg.get_singular(4) {
        return Ok(Json::Bool(*b));
    }
    if let Some(Value::Message(m)) = msg.get_singular(5) {
        return encode_value(m);
    }
    if let Some(Value::Message(m)) = msg.get_singular(6) {
        return encode_value(m);
    }
    Ok(Json::Null)
}

fn decode_proto_value(
    desc: Arc<MessageDescriptor>,
    v: &Json,
    pool: Option<Arc<DescriptorPool>>,
) -> Result<DynamicMessage, ParseError> {
    let mut msg = DynamicMessage::new(desc);
    match v {
        Json::Null => {
            msg.set(1, Value::Enum(0));
        }
        Json::Number(n) => {
            msg.set(2, Value::Double(n.as_f64().unwrap_or(0.0)));
        }
        Json::String(s) => msg.set(3, Value::String(ProtoString::from(s.as_str()))),
        Json::Bool(b) => msg.set(4, Value::Bool(*b)),
        Json::Object(_) => {
            let d = msg
                .descriptor()
                .field(5)
                .and_then(|f| f.message.clone())
                .or_else(|| {
                    pool.as_ref()
                        .and_then(|p| p.get_message("google.protobuf.Struct"))
                });
            if let Some(d) = d {
                msg.set(5, Value::Message(decode_message(d, v, true, pool.clone())?));
            }
        }
        Json::Array(_) => {
            let d = msg
                .descriptor()
                .field(6)
                .and_then(|f| f.message.clone())
                .or_else(|| {
                    pool.as_ref()
                        .and_then(|p| p.get_message("google.protobuf.ListValue"))
                });
            if let Some(d) = d {
                msg.set(6, Value::Message(decode_message(d, v, true, pool)?));
            }
        }
    }
    Ok(msg)
}

fn encode_list_value(msg: &DynamicMessage) -> Result<Json, SerializeError> {
    let mut arr = Vec::new();
    if let Some(items) = msg.get_repeated(1) {
        for v in items {
            if let Value::Message(inner) = v {
                arr.push(encode_value(inner)?);
            }
        }
    }
    Ok(Json::Array(arr))
}

fn decode_list_value(
    desc: Arc<MessageDescriptor>,
    v: &Json,
    pool: Option<Arc<DescriptorPool>>,
) -> Result<DynamicMessage, ParseError> {
    let arr = v
        .as_array()
        .ok_or_else(|| ParseError::new("list must be array"))?;
    let mut msg = DynamicMessage::new(desc.clone());
    let vd = desc.field(1).and_then(|f| f.message.clone()).or_else(|| {
        pool.as_ref()
            .and_then(|p| p.get_message("google.protobuf.Value"))
    });
    if let Some(vd) = vd {
        for item in arr {
            msg.push(
                1,
                Value::Message(decode_message(vd.clone(), item, true, pool.clone())?),
            );
        }
    }
    Ok(msg)
}

fn encode_field_mask(msg: &DynamicMessage) -> Result<Json, SerializeError> {
    let mut paths = Vec::new();
    if let Some(items) = msg.get_repeated(1) {
        for v in items {
            if let Value::String(s) = v {
                paths.push(s.as_bytes());
            }
        }
    }
    field_mask(paths)
}

fn decode_field_mask(desc: Arc<MessageDescriptor>, v: &Json) -> Result<DynamicMessage, ParseError> {
    let mut msg = DynamicMessage::new(desc);
    for path in as_field_mask(v)? {
        msg.push(1, Value::String(ProtoString::from(path.as_str())));
    }
    Ok(msg)
}

fn snake_to_camel_strict(s: &str) -> Result<String, SerializeError> {
    if s.chars().any(|c| c.is_ascii_uppercase())
        || s.contains("__")
        || s.starts_with('_')
        || s.ends_with('_')
    {
        return Err(SerializeError::new(
            "field mask path is not round-trippable",
        ));
    }
    let b = s.as_bytes();
    for i in 0..b.len() {
        if b[i] == b'_' && i + 1 < b.len() && !b[i + 1].is_ascii_lowercase() {
            return Err(SerializeError::new(
                "field mask path is not round-trippable",
            ));
        }
    }
    Ok(snake_to_camel(s))
}

fn snake_to_camel(s: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in s.chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn camel_to_snake(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_uppercase() {
            out.push('_');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn encode_any(msg: &DynamicMessage) -> Result<Json, SerializeError> {
    let type_url = match msg.get_singular(1) {
        Some(Value::String(s)) => s.to_str().unwrap_or("").to_string(),
        _ => String::new(),
    };
    let value_bytes = match msg.get_singular(2) {
        Some(Value::Bytes(b)) => b.as_bytes().to_vec(),
        _ => Vec::new(),
    };
    let type_name = type_url.rsplit('/').next().unwrap_or(type_url.as_str());
    if type_url.is_empty() {
        return Ok(Json::Object(JsonMap::new()));
    }
    if let Some(pool) = msg.pool() {
        if let Some(desc) = pool.get_message(type_name) {
            if let Ok(inner) =
                DynamicMessage::parse_with_pool(desc, Some(pool.clone()), &value_bytes)
            {
                let encoded = encode_value(&inner)?;
                if is_wkt(type_name) {
                    let mut obj = JsonMap::new();
                    obj.insert("@type".into(), Json::String(type_url));
                    obj.insert("value".into(), encoded);
                    return Ok(Json::Object(obj));
                }
                if let Json::Object(mut obj) = encoded {
                    obj.insert("@type".into(), Json::String(type_url));
                    return Ok(Json::Object(obj));
                }
            }
        }
    }
    let mut obj = JsonMap::new();
    obj.insert("@type".into(), Json::String(type_url));
    Ok(Json::Object(obj))
}

fn is_wkt(name: &str) -> bool {
    matches!(
        name,
        "google.protobuf.Timestamp"
            | "google.protobuf.Duration"
            | "google.protobuf.FieldMask"
            | "google.protobuf.Struct"
            | "google.protobuf.Value"
            | "google.protobuf.ListValue"
            | "google.protobuf.DoubleValue"
            | "google.protobuf.FloatValue"
            | "google.protobuf.Int64Value"
            | "google.protobuf.UInt64Value"
            | "google.protobuf.Int32Value"
            | "google.protobuf.UInt32Value"
            | "google.protobuf.BoolValue"
            | "google.protobuf.StringValue"
            | "google.protobuf.BytesValue"
            | "google.protobuf.Any"
    )
}

fn decode_any(
    desc: Arc<MessageDescriptor>,
    v: &Json,
    pool: Option<Arc<DescriptorPool>>,
) -> Result<DynamicMessage, ParseError> {
    let mut msg = DynamicMessage::new(desc);
    if let Some(p) = pool.clone() {
        msg.set_pool(p);
    }
    let Some(obj) = v.as_object() else {
        return Err(ParseError::new("any must be object"));
    };
    let type_url = match obj.get("@type") {
        Some(Json::String(t)) => t.clone(),
        _ => String::new(),
    };
    if type_url.is_empty() {
        if obj.keys().any(|k| k != "@type") {
            return Err(ParseError::new("any missing @type"));
        }
        return Ok(msg);
    }
    msg.set(1, Value::String(ProtoString::from(type_url.as_str())));
    let type_name = type_url.rsplit('/').next().unwrap_or(type_url.as_str());
    if type_name.is_empty() {
        return Err(ParseError::new("any empty type"));
    }
    if let Some(pool) = pool {
        if let Some(inner_desc) = pool.get_message(type_name) {
            let inner_json = if is_wkt(type_name) {
                obj.get("value").cloned().unwrap_or(Json::Null)
            } else {
                let mut rest = obj.clone();
                rest.remove("@type");
                Json::Object(rest)
            };
            let inner = decode_message(inner_desc, &inner_json, true, Some(pool))?;
            let bytes = crate::message::Serialize::serialize(&inner)
                .map_err(|e| ParseError::owned(e.to_string()))?;
            if !bytes.is_empty() {
                msg.set(2, Value::Bytes(ProtoBytes::from(bytes.as_slice())));
            }
        } else {
            return Err(ParseError::owned(format!("unknown any type {type_name}")));
        }
    }
    Ok(msg)
}

fn b64_encode(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let a = chunk[0] as u32;
        let b = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let c = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (a << 16) | (b << 8) | c;
        out.push(T[(n >> 18 & 63) as usize] as char);
        out.push(T[(n >> 12 & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(T[(n >> 6 & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(T[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn b64_decode(s: &str) -> Result<Vec<u8>, ParseError> {
    fn val(c: u8) -> Result<u8, ParseError> {
        match c {
            b'A'..=b'Z' => Ok(c - b'A'),
            b'a'..=b'z' => Ok(c - b'a' + 26),
            b'0'..=b'9' => Ok(c - b'0' + 52),
            b'+' | b'-' => Ok(62),
            b'/' | b'_' => Ok(63),
            _ => Err(ParseError::new("bad base64")),
        }
    }
    let mut bytes: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    while !bytes.is_empty() && bytes.len() % 4 != 0 {
        bytes.push(b'=');
    }
    if bytes.len() % 4 != 0 {
        return Err(ParseError::new("bad base64 length"));
    }
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        let n = ((val(chunk[0])? as u32) << 18)
            | ((val(chunk[1])? as u32) << 12)
            | ((if chunk[2] == b'=' { 0 } else { val(chunk[2])? } as u32) << 6)
            | (if chunk[3] == b'=' { 0 } else { val(chunk[3])? } as u32);
        out.push((n >> 16) as u8);
        if chunk[2] != b'=' {
            out.push((n >> 8) as u8);
        }
        if chunk[3] != b'=' {
            out.push(n as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_multibyte_fraction_is_error_not_panic() {
        // Fuzzer crash shape: multibyte code points in the fraction must not
        // panic byte-based truncation.
        assert!(parse_duration("123.456789éxtras").is_err());
        assert!(parse_duration("0.123456789é").is_err());
        assert!(parse_duration("3.000000001s").is_ok());
    }

    #[test]
    fn timestamp_extremes_are_errors_not_panics() {
        // i32::MIN year: `y - 1` must not overflow.
        assert!(parse_timestamp("-2147483648-01-01T00:00:00Z").is_err());
        // Huge UTC offset: `oh * 3600` must not overflow i64.
        assert!(parse_timestamp("2024-01-01T00:00:00+9999999999999999999:00").is_err());
        // Day zero and month 13: unsigned underflow / garbage dates rejected.
        assert!(parse_timestamp("2024-01-00T00:00:00Z").is_err());
        assert!(parse_timestamp("2024-13-01T00:00:00Z").is_err());
        // Valid control still parses.
        let (sec, nanos) = parse_timestamp("2024-01-01T00:00:00Z").expect("valid timestamp");
        assert_eq!((sec, nanos), (1_704_067_200, 0));
    }
}
