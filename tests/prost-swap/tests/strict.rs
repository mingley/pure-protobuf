//! Derives in a `no_std` crate that denies most lints and forbids others. An
//! `allow` inside generated code is an error where its lint is forbidden.
#![no_std]
#![deny(
    warnings,
    missing_docs,
    missing_debug_implementations,
    unreachable_pub,
    trivial_casts,
    trivial_numeric_casts,
    unused_qualifications,
    unused_results,
    unused_lifetimes,
    single_use_lifetimes,
    let_underscore_drop,
    future_incompatible,
    rust_2018_idioms,
    clippy::all,
    clippy::pedantic,
    clippy::same_name_method
)]
#![forbid(unsafe_code, unused_mut, unused_imports, clippy::unwrap_used)]

use prost::alloc::{boxed::Box, collections::BTreeMap, string::String, vec::Vec};
use protobuf_tonic::FastMessage;

/// Every shape of field.
#[derive(Clone, PartialEq, prost::Message, FastMessage)]
pub struct Shapes {
    /// Its use in generated code must not warn.
    #[deprecated]
    #[prost(int32, tag = "1")]
    pub r#type: i32,
    /// A box.
    #[prost(message, optional, boxed, tag = "2")]
    pub child: Option<Box<Shapes>>,
    /// A oneof.
    #[prost(oneof = "Pick", tags = "3, 4")]
    pub pick: Option<Pick>,
    /// A map of messages.
    #[prost(btree_map = "string, message", tag = "5")]
    pub shapes: BTreeMap<String, Shapes>,
    /// A map of enums.
    #[prost(btree_map = "int32, enumeration(Color)", tag = "6")]
    pub colors: BTreeMap<i32, i32>,
}

/// A oneof, for which prost generates an inherent `merge`.
#[derive(Clone, PartialEq, prost::Oneof, FastMessage)]
pub enum Pick {
    /// A deprecated variant.
    #[deprecated]
    #[prost(string, tag = "3")]
    Some(String),
    /// A message.
    #[prost(message, tag = "4")]
    None(Box<Shapes>),
}

/// An enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, prost::Enumeration, FastMessage)]
#[repr(i32)]
pub enum Color {
    /// Zero.
    Red = 0,
}

/// A message without fields.
#[derive(Clone, Copy, PartialEq, Eq, Hash, prost::Message, FastMessage)]
pub struct Empty {}

/// A type parameter, for which prost's code reads the field.
#[derive(Clone, PartialEq, prost::Message, FastMessage)]
pub struct Generic<T: prost::Message + Default + Clone + PartialEq + core::fmt::Debug> {
    /// One.
    #[prost(message, optional, tag = "1")]
    pub one: Option<T>,
    /// Many.
    #[prost(message, repeated, tag = "2")]
    pub many: Vec<T>,
}

#[test]
fn strict_types_encode_as_prost_does() {
    use prost::Message as _;

    let leaf = Shapes {
        pick: Some(Pick::None(Box::default())),
        colors: BTreeMap::from([(1, 0), (2, 7)]),
        ..Shapes::default()
    };
    let message = Generic {
        one: Some(leaf.clone()),
        many: Vec::from([Shapes::default(), leaf]),
    };
    let wire = message.fast_encode_to_vec();
    assert_eq!(wire, message.encode_to_vec());
    assert_eq!(Generic::fast_decode(wire.into()), Ok(message));
    assert_eq!(Empty {}.fast_encode_to_vec(), Empty {}.encode_to_vec());
}
