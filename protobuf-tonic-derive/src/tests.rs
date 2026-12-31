#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test assertions"
)]

use crate::attr::{Field, Kind, Label, MapTy, TokenString};
use crate::expand;
use quote::quote;
use syn::{Attribute, parse_quote};

fn field(attr: Attribute) -> Field {
    Field::parse(&[attr], Some(9)).unwrap()
}

fn error(attr: Attribute, next_tag: Option<u32>) -> String {
    match Field::parse(&[attr], next_tag) {
        Err(error) => error.to_string(),
        Ok(field) => panic!("accepted: {field:?}"),
    }
}

/// Codec, label, packed and default of a scalar field.
fn scalar(attr: Attribute) -> (&'static str, Option<Label>, bool, Option<String>) {
    match field(attr).kind {
        Kind::Scalar {
            ty,
            label,
            packed,
            default,
        } => {
            let default = default.map(|tokens| tokens.0.to_string());
            (ty.codec, label, packed, default)
        }
        other => panic!("not a scalar: {other:?}"),
    }
}

#[test]
fn numeric_fields_are_packed_unless_told_otherwise() {
    let repeated = Some(Label::Repeated);
    assert_eq!(
        scalar(parse_quote!(#[prost(int32, repeated, tag = "1")])),
        ("Int32", repeated, true, None)
    );
    assert_eq!(
        scalar(parse_quote!(#[prost(int32, repeated, packed = "false", tag = "1")])),
        ("Int32", repeated, false, None)
    );
    assert_eq!(
        scalar(parse_quote!(#[prost(sfixed64, repeated, packed, tag = "1")])),
        ("Sfixed64", repeated, true, None)
    );
    assert_eq!(
        scalar(parse_quote!(#[prost(string, repeated, tag = "1")])),
        ("Str", repeated, false, None)
    );
    assert_eq!(
        scalar(parse_quote!(#[prost(bool, tag = "1")])),
        ("Bool", None, false, None)
    );
}

#[test]
fn both_bytes_types_are_told_apart() {
    assert_eq!(
        scalar(parse_quote!(#[prost(bytes, tag = "1")])).0,
        "BytesVec"
    );
    assert_eq!(
        scalar(parse_quote!(#[prost(bytes = "vec", tag = "1")])).0,
        "BytesVec"
    );
    assert_eq!(
        scalar(parse_quote!(#[prost(bytes = "bytes", tag = "1")])).0,
        "BytesShared"
    );
}

#[test]
fn tags_accept_every_spelling() {
    assert_eq!(field(parse_quote!(#[prost(int32, tag = "7")])).tags, [7]);
    assert_eq!(field(parse_quote!(#[prost(int32, tag = 7)])).tags, [7]);
    assert_eq!(field(parse_quote!(#[prost(int32, tag(7))])).tags, [7]);
    // Prost numbers a field without a tag after the one before it.
    assert_eq!(field(parse_quote!(#[prost(int32)])).tags, [9]);
    let oneof = field(parse_quote!(#[prost(oneof = "a::B", tags = "4, 5,1")]));
    assert_eq!(oneof.tags, [4, 5, 1]);
    assert_eq!(
        oneof.kind,
        Kind::Oneof {
            ty: TokenString(quote!(a::B))
        }
    );
}

#[test]
fn messages_without_a_label_are_optional() {
    let kind = |attr| field(attr).kind;
    assert_eq!(
        kind(parse_quote!(#[prost(message, tag = "1")])),
        Kind::Message(Label::Optional)
    );
    assert_eq!(
        kind(parse_quote!(#[prost(message, optional, boxed, tag = "1")])),
        Kind::Message(Label::Optional)
    );
    assert_eq!(
        kind(parse_quote!(#[prost(group, repeated, tag = "1")])),
        Kind::Group(Label::Repeated)
    );
}

#[test]
fn maps_parse_keys_and_values() {
    let Kind::Map { map, key, value } =
        field(parse_quote!(#[prost(btree_map = "string, enumeration(a::Color)", tag = "1")])).kind
    else {
        panic!("not a map");
    };
    assert_eq!((map, key.codec), (MapTy::BTree, "Str"));
    let value = value.unwrap();
    assert_eq!(value.codec, "Int32");
    assert_eq!(value.enumeration, Some(TokenString(quote!(a::Color))));

    let kind = field(parse_quote!(#[prost(map = "sint32, message", tag = "1")])).kind;
    assert!(
        matches!(kind, Kind::Map { map: MapTy::Hash, ref key, value: None } if key.codec == "Sint32")
    );
}

#[test]
fn defaults_keep_their_type() {
    let default = |attr| scalar(attr).3.unwrap();
    assert_eq!(
        default(parse_quote!(#[prost(int32, required, tag = "1", default = "-5")])),
        "- 5"
    );
    assert_eq!(
        default(parse_quote!(#[prost(enumeration = "E", tag = "1", default = "Red")])),
        "E :: Red as i32"
    );
    assert!(
        default(parse_quote!(#[prost(double, tag = "1", default = "-inf")]))
            .ends_with("NEG_INFINITY")
    );
    // A string default that looks like a number stays a string.
    assert_eq!(
        default(parse_quote!(#[prost(string, tag = "1", default = "5")])),
        "\"5\""
    );
    assert_eq!(
        default(parse_quote!(#[prost(bytes = "vec", tag = "1", default = b"\x00a")])),
        "(b\"\\x00a\" as & [u8])"
    );
}

#[test]
fn bad_attributes_are_errors() {
    assert_eq!(
        error(parse_quote!(#[prost(int32, surprise, tag = "1")]), None),
        "invalid prost attribute"
    );
    assert_eq!(
        error(parse_quote!(#[prost(tag = "1")]), None),
        "missing prost type attribute"
    );
    assert_eq!(
        error(parse_quote!(#[prost(int32)]), None),
        "missing prost tag attribute"
    );
    assert_eq!(
        error(parse_quote!(#[prost(int32, tag = "0")]), None),
        "invalid field number"
    );
    assert_eq!(
        error(parse_quote!(#[prost(map = "string", tag = "1")]), None),
        "invalid prost attribute"
    );
}

#[test]
fn enumerations_and_unknown_shapes() {
    let plain = parse_quote! {
        enum Color { Red = 0, Blue = 1 }
    };
    assert!(expand(&plain).unwrap().is_empty());
    let named = parse_quote! {
        enum Kind { #[prost(int32, tag = "1")] A { x: i32 } }
    };
    assert!(expand(&named).is_err());
    let map = parse_quote! {
        enum Kind { #[prost(map = "int32, int32", tag = "1")] A(X) }
    };
    assert!(expand(&map).is_err());
}

/// Applications can forbid `unsafe` in the module that holds their
/// generated messages.
#[test]
fn generated_code_has_no_unsafe() {
    let message = parse_quote! {
        struct M {
            #[prost(message, repeated, tag = "2")]
            a: Vec<M>,
            #[prost(oneof = "K", tags = "3")]
            b: Option<K>,
        }
    };
    let oneof = parse_quote! {
        enum K { #[prost(group, tag = "3")] A(M) }
    };
    for input in [message, oneof] {
        let code = expand(&input).unwrap().to_string();
        assert!(!code.contains("unsafe"));
        assert!(code.contains(&quote!(::protobuf_tonic).to_string()));
    }
}
