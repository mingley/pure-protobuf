//! The `#[prost(...)]` field attributes, with the meaning that
//! `prost-derive` 0.14 gives them.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{
    Attribute, Error, Expr, ExprLit, Ident, Lit, LitInt, Meta, Path, Result, Token, parse_str,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Label {
    Optional,
    Required,
    Repeated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MapTy {
    Hash,
    BTree,
}

/// A scalar type, named after its codec in `protobuf_tonic::fast::__private`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Scalar {
    pub(crate) codec: &'static str,
    /// Wire type of one unpacked value.
    pub(crate) wire: u32,
    /// Set for enumerations, whose default can differ from 0.
    pub(crate) enumeration: Option<TokenString>,
}

impl Scalar {
    fn new(codec: &'static str, wire: u32) -> Self {
        Self {
            codec,
            wire,
            enumeration: None,
        }
    }

    pub(crate) fn is_numeric(&self) -> bool {
        self.wire != 2
    }

    fn enumeration(path: Path) -> Self {
        Self {
            enumeration: Some(TokenString::new(&path)),
            ..Self::new("Int32", 0)
        }
    }

    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "double" => Self::new("Double", 1),
            "float" => Self::new("Float", 5),
            "int32" => Self::new("Int32", 0),
            "int64" => Self::new("Int64", 0),
            "uint32" => Self::new("Uint32", 0),
            "uint64" => Self::new("Uint64", 0),
            "sint32" => Self::new("Sint32", 0),
            "sint64" => Self::new("Sint64", 0),
            "fixed32" => Self::new("Fixed32", 5),
            "fixed64" => Self::new("Fixed64", 1),
            "sfixed32" => Self::new("Sfixed32", 5),
            "sfixed64" => Self::new("Sfixed64", 1),
            "bool" => Self::new("Bool", 0),
            "string" => Self::new("Str", 2),
            "bytes" => Self::new("BytesVec", 2),
            _ => return None,
        })
    }

    /// A key or value type inside a map attribute.
    fn in_map(name: &str) -> Result<Option<Self>> {
        let name = name.trim();
        if let Some(rest) = name.strip_prefix("enumeration") {
            let path = rest
                .trim()
                .strip_prefix(['(', '<'])
                .and_then(|rest| rest.strip_suffix([')', '>']));
            return path
                .map(|path| parse_str(path.trim()).map(Self::enumeration))
                .transpose();
        }
        Ok(Self::named(name))
    }

    /// The default of a field without a `default` attribute.
    pub(crate) fn zero(&self) -> TokenStream {
        match &self.enumeration {
            Some(path) => quote!(#path::default() as i32),
            None => quote!(::core::default::Default::default()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Scalar {
        ty: Scalar,
        /// `None` is a proto3 field without presence.
        label: Option<Label>,
        packed: bool,
        /// The literal of a proto2 default.
        default: Option<TokenString>,
    },
    Message(Label),
    Group(Label),
    Map {
        map: MapTy,
        key: Scalar,
        /// `None` is a message.
        value: Option<Scalar>,
    },
    Oneof {
        ty: TokenString,
    },
}

/// Tokens that compare by their text. The syntax types of `syn` compare
/// only with its `extra-traits` feature.
#[derive(Clone, Debug)]
pub(crate) struct TokenString(pub(crate) TokenStream);

impl TokenString {
    pub(crate) fn new(tokens: &impl ToTokens) -> Self {
        Self(tokens.to_token_stream())
    }
}

impl ToTokens for TokenString {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        self.0.to_tokens(tokens);
    }
}

impl PartialEq for TokenString {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_string() == other.0.to_string()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Field {
    pub(crate) kind: Kind,
    /// One field number, or all numbers of a oneof.
    pub(crate) tags: Vec<u32>,
}

/// The items of every `#[prost(...)]` in `attrs`.
pub(crate) fn items(attrs: &[Attribute], name: &str) -> Result<Vec<Meta>> {
    let mut items = Vec::new();
    for attr in attrs {
        if let Meta::List(list) = &attr.meta
            && list.path.is_ident(name)
        {
            let parser = Punctuated::<Meta, Token![,]>::parse_terminated;
            items.extend(parser.parse2(list.tokens.clone())?);
        }
    }
    Ok(items)
}

/// The value of `name = "text"`.
fn text(meta: &Meta) -> Option<String> {
    match meta {
        Meta::NameValue(pair) => match &pair.value {
            Expr::Lit(ExprLit {
                lit: Lit::Str(text),
                ..
            }) => Some(text.value()),
            _ => None,
        },
        _ => None,
    }
}

fn invalid<T>(meta: &Meta) -> Result<T> {
    Err(Error::new_spanned(meta, "invalid prost attribute"))
}

/// `name`, `name = "true"`, `name = true` or `name(true)`.
fn boolean(meta: &Meta) -> Result<bool> {
    let lit = match meta {
        Meta::Path(_) => return Ok(true),
        Meta::List(list) => list.parse_args::<syn::LitBool>()?,
        Meta::NameValue(pair) => match &pair.value {
            Expr::Lit(ExprLit {
                lit: Lit::Bool(lit),
                ..
            }) => lit.clone(),
            _ => match text(meta) {
                Some(text) => parse_str(&text)?,
                None => return invalid(meta),
            },
        },
    };
    Ok(lit.value)
}

fn number(text: &str, meta: &Meta) -> Result<u32> {
    match text.trim().parse() {
        Ok(tag @ 1..=0x1fff_ffff) => Ok(tag),
        _ => Err(Error::new_spanned(meta, "invalid field number")),
    }
}

/// `tag = "1"`, `tag = 1`, `tag(1)`, `tags = "1, 2"` or `tags(1, 2)`.
fn numbers(meta: &Meta) -> Result<Vec<u32>> {
    if let Some(text) = text(meta) {
        return text.split(',').map(|part| number(part, meta)).collect();
    }
    let literals = match meta {
        Meta::List(list) => {
            let parser = Punctuated::<LitInt, Token![,]>::parse_terminated;
            list.parse_args_with(parser)?.into_iter().collect()
        }
        Meta::NameValue(pair) => match &pair.value {
            Expr::Lit(ExprLit {
                lit: Lit::Int(lit), ..
            }) => vec![lit.clone()],
            _ => return invalid(meta),
        },
        Meta::Path(_) => return invalid(meta),
    };
    literals
        .iter()
        .map(|lit| number(lit.base10_digits(), meta))
        .collect()
}

/// A path in `name = "path"` or `name(path)`.
fn path(meta: &Meta) -> Result<Path> {
    match (text(meta), meta) {
        (Some(text), _) => parse_str(&text),
        (None, Meta::List(list)) => list.parse_args(),
        _ => invalid(meta),
    }
}

/// `map = "key, value"` or `map(key, value)`.
fn map(meta: &Meta) -> Result<(Scalar, Option<Scalar>)> {
    let pair = match (text(meta), meta) {
        (Some(text), _) => text,
        (None, Meta::List(list)) => list.tokens.to_string(),
        _ => return invalid(meta),
    };
    let Some((key, value)) = pair.split_once(',') else {
        return invalid(meta);
    };
    let Some(key) = Scalar::in_map(key)? else {
        return invalid(meta);
    };
    match (Scalar::in_map(value)?, value.trim()) {
        (None, "message") => Ok((key, None)),
        (None, _) => invalid(meta),
        (value, _) => Ok((key, value)),
    }
}

/// The tokens of a default value. Prost accepts a literal, and a string
/// that holds a literal, a negative number, `inf`, `-inf`, `nan` or the
/// name of an enum variant.
fn default_value(ty: &Scalar, meta: &Meta) -> Result<TokenStream> {
    let Meta::NameValue(pair) = meta else {
        return invalid(meta);
    };
    let float = match ty.codec {
        "Float" => Some(quote!(::core::primitive::f32)),
        "Double" => Some(quote!(::core::primitive::f64)),
        _ => None,
    };
    let value = match &pair.value {
        Expr::Lit(ExprLit {
            lit: Lit::Str(text),
            ..
        }) if ty.codec != "Str" => {
            let text = text.value();
            let text = text.trim();
            if let Some(path) = &ty.enumeration {
                let variant: Ident = parse_str(text)?;
                return Ok(quote!(#path::#variant as i32));
            }
            match (&float, text) {
                (Some(float), "inf") => return Ok(quote!(#float::INFINITY)),
                (Some(float), "-inf") => return Ok(quote!(#float::NEG_INFINITY)),
                (Some(float), "nan") => return Ok(quote!(#float::NAN)),
                _ => parse_str::<Expr>(text)?,
            }
        }
        value => value.clone(),
    };
    Ok(match float {
        // An integer literal is allowed for a float.
        Some(float) => quote!((#value as #float)),
        None if ty.codec.starts_with("Bytes") => quote!((#value as &[u8])),
        None => quote!(#value),
    })
}

impl Field {
    /// Parse the attributes of one struct field, or of one oneof variant
    /// if `next_tag` is `None`.
    pub(crate) fn parse(attrs: &[Attribute], next_tag: Option<u32>) -> Result<Self> {
        let mut scalar = None;
        let mut message = None;
        let mut maps = None;
        let mut oneof = None;
        let mut label = None;
        let mut packed = None;
        let mut default = None;
        let mut tags = Vec::new();
        for meta in items(attrs, "prost")? {
            let name = meta.path().get_ident().map(Ident::to_string);
            let name = name.unwrap_or_default();
            match name.as_str() {
                "optional" => label = Some(Label::Optional),
                "required" => label = Some(Label::Required),
                "repeated" => label = Some(Label::Repeated),
                "packed" => packed = Some(boolean(&meta)?),
                "tag" | "tags" => tags = numbers(&meta)?,
                "default" => default = Some(meta),
                "boxed" => {}
                "message" | "group" => message = Some(name == "message"),
                "oneof" => oneof = Some(path(&meta)?),
                "map" | "hash_map" => maps = Some((MapTy::Hash, map(&meta)?)),
                "btree_map" => maps = Some((MapTy::BTree, map(&meta)?)),
                "enumeration" => scalar = Some(Scalar::enumeration(path(&meta)?)),
                "bytes" if text(&meta).as_deref() == Some("bytes") => {
                    scalar = Some(Scalar::new("BytesShared", 2));
                }
                _ => match Scalar::named(&name) {
                    Some(ty) => scalar = Some(ty),
                    None => return invalid(&meta),
                },
            }
        }
        if tags.is_empty() {
            match next_tag {
                Some(tag) if oneof.is_none() => tags.push(tag),
                _ => return Err(Error::new(Span::call_site(), "missing prost tag attribute")),
            }
        }
        let kind = if let Some(ty) = scalar {
            let packed = label == Some(Label::Repeated) && packed.unwrap_or(ty.is_numeric());
            let default = default
                .map(|meta| default_value(&ty, &meta).map(TokenString))
                .transpose()?;
            Kind::Scalar {
                label,
                packed,
                default,
                ty,
            }
        } else if let Some(message) = message {
            // Prost reads a message field without a label as optional.
            let label = label.unwrap_or(Label::Optional);
            if message {
                Kind::Message(label)
            } else {
                Kind::Group(label)
            }
        } else if let Some((map, (key, value))) = maps {
            Kind::Map { map, key, value }
        } else if let Some(ty) = oneof {
            Kind::Oneof {
                ty: TokenString::new(&ty),
            }
        } else {
            return Err(Error::new(
                Span::call_site(),
                "missing prost type attribute",
            ));
        };
        Ok(Self { kind, tags })
    }
}

/// The type named by `#[fast_message(remote = "...")]`.
pub(crate) fn remote(attrs: &[Attribute]) -> Result<Option<Path>> {
    let mut remote = None;
    for meta in items(attrs, "fast_message")? {
        match text(&meta) {
            Some(text) if meta.path().is_ident("remote") => remote = Some(parse_str(&text)?),
            _ => return Err(Error::new_spanned(meta, "unknown fast_message attribute")),
        }
    }
    Ok(remote)
}
