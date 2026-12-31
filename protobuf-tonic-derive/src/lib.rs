//! `#[derive(FastMessage)]` for messages that prost generates.
//!
//! Use this through the `protobuf-tonic` crate, which re-exports the macro
//! next to the trait it implements.

mod attr;
#[cfg(test)]
mod tests;

use attr::{Field, Kind, Label, MapTy, Scalar};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Error, Fields, Index, Result};

/// Give a prost message a faster encoder and decoder.
///
/// Reads the `#[prost(...)]` attributes that `prost::Message` and
/// `prost::Oneof` read. Also accepts a `prost::Enumeration`, which needs
/// no code, so that one attribute can apply to every generated type.
#[proc_macro_derive(FastMessage, attributes(prost, fast_message))]
pub fn fast_message(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = syn::parse_macro_input!(input as DeriveInput);
    expand(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Messages with more fields than this skip the pass that expects fields
/// in order: too many absent fields cost more than the prediction saves.
const IN_ORDER_FIELDS: usize = 32;

/// Messages with more fields than this always use the back-to-front
/// encoder, which costs less than prost once several fields are set.
const TINY_FIELDS: usize = 16;

/// The same limit for messages that can be written in place.
const IN_PLACE_FIELDS: usize = 32;

/// A shared `bytes` field dominates the decode of a message with no more
/// fields than this. One more if it is not the last field, because then the
/// buffer cannot move into it.
const SHARED_FIELDS: usize = 2;

fn expand(input: &DeriveInput) -> Result<TokenStream> {
    match &input.data {
        Data::Struct(data) => message(input, &data.fields),
        Data::Enum(data) => {
            let plain = |fields: &Fields| matches!(fields, Fields::Unit);
            if data.variants.iter().all(|variant| plain(&variant.fields)) {
                return Ok(TokenStream::new());
            }
            oneof(input, data)
        }
        Data::Union(_) => Err(Error::new_spanned(
            &input.ident,
            "FastMessage cannot be derived for a union",
        )),
    }
}

/// The type to implement the traits for.
fn target(input: &DeriveInput) -> Result<TokenStream> {
    let ident = &input.ident;
    Ok(match attr::remote(&input.attrs)? {
        Some(path) => quote!(#path),
        None => quote!(#ident),
    })
}

/// Lints that users can deny and generated code does not control.
fn allow() -> TokenStream {
    quote! {
        #[automatically_derived]
        #[allow(
            deprecated,
            unused_variables,
            unused_mut,
            unused_imports,
            unused_assignments,
            clippy::all,
            clippy::pedantic,
            clippy::nursery,
            clippy::restriction,
            reason = "generated code"
        )]
    }
}

impl Scalar {
    fn codec(&self) -> TokenStream {
        // Prost names the Rust type only on plain fields. Oneof variants and
        // map values say `bytes` for both types, so inference decides.
        if self.codec == "BytesVec" {
            return quote!(__p::any_bytes());
        }
        let codec = Ident::new(self.codec, Span::call_site());
        quote!(__p::#codec)
    }
}

/// Key of the field `number` with the wire type `wire`.
fn key(number: u32, wire: u32) -> u32 {
    number << 3 | wire
}

/// Code for one struct field.
struct Parts {
    /// Keys, as a pattern, and the expression that merges the value after
    /// the key. The expression yields the new cursor.
    arms: Vec<(TokenStream, TokenStream)>,
    /// Statement that writes the field.
    write: TokenStream,
    /// The same for front-to-back output, which has no code for lists,
    /// maps and groups.
    flat: Option<TokenStream>,
    /// Whether the field may be part of a tiny message, if that depends on
    /// its value.
    tiny: Option<TokenStream>,
}

fn field_parts(place: &TokenStream, field: &Field) -> Parts {
    let number = field.tags.iter().copied().min().unwrap_or(1);
    let arm = |tag: u32, merge: TokenStream| (quote!(#tag), merge);
    let fixed = |ty: &TokenStream, label: Label, wire: u32| {
        let tag = key(number, wire);
        let (merge, write) = match label {
            Label::Optional => (
                quote!(__p::optional(#ty, &mut #place, cur, depth, cx)?),
                quote! {
                    if let ::core::option::Option::Some(value) = &#place {
                        __p::Ty::put(#ty, value, #tag, w);
                    }
                },
            ),
            Label::Required => (
                quote!(__p::Ty::merge(#ty, &mut #place, cur, depth, cx)?),
                quote!(__p::Ty::put(#ty, &#place, #tag, w);),
            ),
            Label::Repeated => (
                quote!(__p::repeated(#ty, &mut #place, #tag, cur, depth, cx)?),
                quote!(__p::put_repeated(#ty, &#place, #tag, w);),
            ),
        };
        (arm(tag, merge), write)
    };
    match &field.kind {
        Kind::Scalar {
            ty,
            label,
            packed,
            default,
        } => {
            let codec = ty.codec();
            let (one, write) = fixed(&codec, label.unwrap_or(Label::Required), ty.wire);
            if *label == Some(Label::Repeated) {
                let few = Some(quote!(__p::few_scalars(#place.len())));
                if !ty.is_numeric() {
                    return Parts {
                        arms: vec![one],
                        write,
                        flat: None,
                        tiny: few,
                    };
                }
                let tag = key(number, 2);
                let run = arm(tag, quote!(__p::packed(#codec, &mut #place, cur)?));
                return if *packed {
                    Parts {
                        arms: vec![run, one],
                        write: quote!(__p::put_packed(#codec, &#place, #tag, w);),
                        flat: None,
                        tiny: few,
                    }
                } else {
                    Parts {
                        arms: vec![one, run],
                        write,
                        flat: None,
                        tiny: few,
                    }
                };
            }
            let tag = key(number, ty.wire);
            let flat = match label {
                Some(Label::Optional) => quote! {
                    if let ::core::option::Option::Some(value) = &#place {
                        __p::Plain::put_flat(#codec, value, #tag, w);
                    }
                },
                _ => quote!(__p::Plain::put_flat(#codec, &#place, #tag, w);),
            };
            // A field without presence is left out at its default.
            let present = match (label, default) {
                (Some(_), _) => None,
                (None, Some(default)) => {
                    let default = &default.0;
                    Some(quote!(#place != #default))
                }
                (None, None) if !ty.is_numeric() => Some(quote!(!#place.is_empty())),
                (None, None) => Some(match ty.enumeration {
                    Some(_) => {
                        let zero = ty.zero();
                        quote!(#place != #zero)
                    }
                    None => quote!(!__p::is_zero(&#place)),
                }),
            };
            let guard = |body: TokenStream| match &present {
                Some(present) => quote!(if #present { #body }),
                None => body,
            };
            Parts {
                arms: vec![one],
                write: guard(write),
                flat: Some(guard(flat)),
                tiny: None,
            }
        }
        Kind::Message(label) | Kind::Group(label) => {
            let probe = match label {
                Label::Optional => quote!(probe_optional),
                Label::Required => quote!(probe),
                Label::Repeated => quote!(probe_repeated),
            };
            let mut ty = quote!((&__p::#probe(&#place)).kind());
            let mut wire = 2;
            if matches!(field.kind, Kind::Group(_)) {
                ty = quote!(__p::Group(#ty, #number));
                wire = 3;
            }
            let (one, write) = fixed(&quote!(kind), *label, wire);
            let bind = |body: TokenStream| quote!({ let kind = #ty; #body });
            let len = match label {
                Label::Optional => quote!(::core::primitive::usize::from(#place.is_some())),
                Label::Required => quote!(1),
                Label::Repeated => quote!(#place.len()),
            };
            let tag = key(number, wire);
            let flat = match label {
                _ if wire == 3 => None,
                Label::Optional => Some(quote! {
                    if let ::core::option::Option::Some(value) = &#place {
                        __p::Plain::put_flat(kind, value, #tag, w);
                    }
                }),
                Label::Required => Some(quote!(__p::Plain::put_flat(kind, &#place, #tag, w);)),
                Label::Repeated => None,
            };
            let tiny = match wire {
                // Groups are rare. A message that has one is not tiny.
                3 => quote!(#len == 0),
                _ => bind(quote!(__p::few(kind, #len))),
            };
            Parts {
                arms: vec![(one.0, bind(one.1))],
                write: bind(write),
                flat: flat.map(bind),
                tiny: Some(tiny),
            }
        }
        Kind::Map { map, key: k, value } => {
            let tag = key(number, 2);
            let k = k.codec();
            let name = match map {
                MapTy::Hash => "hash_map",
                MapTy::BTree => "btree_map",
            };
            let merge = format_ident!("{name}");
            let write = format_ident!("put_{name}");
            let probe = format_ident!("probe_{name}");
            let (v, default) = match value {
                Some(value) => (value.codec(), value.zero()),
                None => (
                    quote!((&__p::#probe(&#place)).kind()),
                    quote!(::core::default::Default::default()),
                ),
            };
            Parts {
                arms: vec![arm(
                    tag,
                    quote!({
                        let types = (#k, #v);
                        __p::#merge(types, || #default, &mut #place, #tag, cur, depth, cx)?
                    }),
                )],
                write: quote!({
                    let types = (#k, #v);
                    __p::#write(types, || #default, &#place, #tag, w);
                }),
                flat: None,
                tiny: Some(match value {
                    Some(_) => quote!(__p::few_scalars(#place.len())),
                    None => quote!(__p::few(#v, #place.len())),
                }),
            }
        }
        Kind::Oneof { ty } => {
            // The variant checks the wire type. An end-group key is not a
            // field, so it stays with the unknown keys.
            let arms = field.tags.iter().map(|&number| {
                let (first, group) = (key(number, 0), key(number, 3));
                let (fixed32, last) = (key(number, 5), key(number, 7));
                quote!(#first..=#group | #fixed32..=#last)
            });
            Parts {
                arms: vec![(
                    quote!(#(#arms)|*),
                    quote!(<#ty as __p::WireOneof>::merge(&mut #place, tag, cur, depth, cx)?),
                )],
                write: quote! {
                    if let ::core::option::Option::Some(oneof) = &#place {
                        __p::WireOneof::write(oneof, w);
                    }
                },
                flat: Some(quote! {
                    if let ::core::option::Option::Some(oneof) = &#place {
                        __p::WireOneof::write_flat(oneof, w);
                    }
                }),
                tiny: Some(quote!(#place.as_ref().is_none_or(__p::WireOneof::tiny))),
            }
        }
    }
}

fn message(input: &DeriveInput, fields: &Fields) -> Result<TokenStream> {
    let target = target(input)?;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let ty_generics = attr::remote(&input.attrs)?.is_none().then_some(ty_generics);

    let mut next_tag = 1;
    let mut parsed = Vec::new();
    for (i, field) in fields.iter().enumerate() {
        let place = match &field.ident {
            Some(ident) => quote!(self.#ident),
            None => {
                let index = Index::from(i);
                quote!(self.#index)
            }
        };
        let field = Field::parse(&field.attrs, Some(next_tag))?;
        next_tag = field.tags.iter().max().map_or(next_tag, |tag| tag + 1);
        parsed.push((place, field));
    }
    // Prost writes fields in the order of their lowest number.
    parsed.sort_by_key(|(_, field)| field.tags.iter().copied().min());

    let parts: Vec<_> = parsed
        .iter()
        .map(|(place, field)| field_parts(place, field))
        .collect();
    let in_order = parts.iter().filter_map(|part| part.arms.first());
    let in_order = in_order.map(|(keys, merge)| {
        quote! {
            if ::core::matches!(tag, #keys) {
                cur = #merge;
                (tag, cur) = cur.tag()?;
            }
        }
    });
    let in_order = (parts.len() <= IN_ORDER_FIELDS).then(|| quote!(#(#in_order)*));
    let arms = parts.iter().flat_map(|part| &part.arms);
    let arms = arms.map(|(keys, merge)| quote!(#keys => #merge,));
    let writes = parts.iter().rev().map(|part| &part.write);
    let is_shared = |kind: &Kind| match kind {
        Kind::Scalar { ty, label, .. } => {
            ty.codec == "BytesShared" && *label != Some(Label::Repeated)
        }
        _ => false,
    };
    let is_plain =
        |kind: &Kind| matches!(kind, Kind::Scalar { label, .. } if *label != Some(Label::Repeated));
    let shared_last = parsed
        .last()
        .is_some_and(|(_, field)| is_shared(&field.kind));
    let shared = parsed.len() <= SHARED_FIELDS + usize::from(!shared_last)
        && parsed.iter().all(|(_, field)| is_plain(&field.kind))
        && parsed.iter().any(|(_, field)| is_shared(&field.kind));
    let oneofs = parsed.iter().filter_map(|(_, field)| match &field.kind {
        Kind::Oneof { ty } => Some(ty),
        _ => None,
    });
    let plain = parsed.iter().all(|(_, field)| match &field.kind {
        Kind::Oneof { .. } => true,
        kind => is_plain(kind),
    });
    let numbers = parsed
        .iter()
        .all(|(_, field)| matches!(&field.kind, Kind::Scalar { ty, .. } if ty.is_numeric()));
    // Even writing in place needs a measurement first.
    let in_place = !numbers || parsed.len() > 1;
    let flat: Option<Vec<_>> = parts.iter().map(|part| part.flat.as_ref()).collect();
    let flat = flat.map(|flat| {
        quote! {
            const FLAT: bool = #plain #(&& <#oneofs as __p::WireOneof>::FLAT)*;
            const IN_PLACE: bool = #in_place;
            #[inline(always)]
            fn write_flat(&self, w: &mut __p::Flat<'_>) {
                #(#flat)*
            }
        }
    });
    let tiny = parts.iter().filter_map(|part| part.tiny.as_ref());
    let limit = match flat {
        Some(_) => IN_PLACE_FIELDS,
        None => TINY_FIELDS,
    };
    let tiny = (parts.len() <= limit).then(|| {
        quote! {
            const NUMBERS: bool = #numbers;
            #[inline(always)]
            fn tiny(&self) -> bool {
                true #(&& #tiny)*
            }
            #flat
        }
    });
    let numbers = parsed.iter().flat_map(|(_, field)| &field.tags);
    let known = if parsed.is_empty() {
        quote!(false)
    } else {
        quote!(::core::matches!(tag >> 3, #(#numbers)|*))
    };
    let allow = allow();

    Ok(quote! {
        const _: () = {
            use ::protobuf_tonic::__private as __p;
            use __p::{ForeignKind as _, NativeKind as _};

            #allow
            impl #impl_generics __p::Wire for #target #ty_generics #where_clause {
                fn merge<'__a>(
                    &mut self,
                    mut cur: __p::Cur<'__a>,
                    depth: u32,
                    close: u32,
                    cx: &mut __p::Cx<'__a>,
                ) -> ::core::option::Option<__p::Cur<'__a>> {
                    let mut tag;
                    (tag, cur) = cur.tag()?;
                    #in_order
                    loop {
                        cur = match tag {
                            #(#arms)*
                            _ if tag == close => return cur.finish(tag),
                            _ => __p::skip(tag, cur, depth, #known)?,
                        };
                        (tag, cur) = cur.tag()?;
                    }
                }

                const SHARED: bool = #shared;

                fn write(&self, w: &mut __p::Writer<'_>) {
                    #(#writes)*
                }

                #tiny
            }

            #allow
            impl #impl_generics ::protobuf_tonic::FastMessage for #target #ty_generics #where_clause {
                #[inline]
                fn fast_decode(
                    bytes: __p::bytes::Bytes,
                ) -> ::core::result::Result<Self, __p::prost::DecodeError> {
                    __p::decode(bytes)
                }
                #[inline]
                fn fast_encode_to_vec(&self) -> __p::prost::alloc::vec::Vec<u8> {
                    __p::encode_to_vec(self)
                }
                #[inline]
                fn fast_encode<__B: __p::bytes::BufMut>(&self, buf: &mut __B) {
                    __p::encode(self, buf);
                }
                #[inline]
                fn __decode_frame(
                    buf: &mut __p::DecodeBuf<'_>,
                ) -> ::core::result::Result<Self, __p::prost::DecodeError> {
                    __p::decode_frame(buf)
                }
                #[inline]
                fn __encode_tiny_frame(&self, buf: &mut __p::EncodeBuf<'_>) -> bool {
                    __p::encode_tiny_frame(self, buf)
                }
                #[inline]
                fn __encode_frame(&self, buf: &mut __p::EncodeBuf<'_>) {
                    __p::encode_frame(self, buf);
                }
            }
        };
    })
}

fn oneof(input: &DeriveInput, data: &syn::DataEnum) -> Result<TokenStream> {
    let target = target(input)?;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let ty_generics = attr::remote(&input.attrs)?.is_none().then_some(ty_generics);

    let mut merges = Vec::new();
    let mut writes = Vec::new();
    let mut flat = Vec::new();
    let mut tiny = Vec::new();
    let mut plain = true;
    for variant in &data.variants {
        let ident = &variant.ident;
        if !matches!(&variant.fields, Fields::Unnamed(fields) if fields.unnamed.len() == 1) {
            let message = "a oneof variant must have one unnamed field";
            return Err(Error::new_spanned(variant, message));
        }
        let make = quote!(Self::#ident);
        let field = Field::parse(&variant.attrs, None)?;
        let [number] = field.tags.as_slice() else {
            let message = "a oneof variant must have one tag";
            return Err(Error::new_spanned(variant, message));
        };
        let kind = quote!((&__p::probe_variant(#make)).kind());
        let (ty, wire) = match &field.kind {
            Kind::Scalar { ty, .. } => (ty.codec(), ty.wire),
            Kind::Message(_) => (kind, 2),
            Kind::Group(_) => (quote!(__p::Group(#kind, #number)), 3),
            Kind::Map { .. } | Kind::Oneof { .. } => {
                let message = "a oneof variant cannot be a map or another oneof";
                return Err(Error::new_spanned(variant, message));
            }
        };
        let tag = key(*number, wire);
        let value = format_ident!("value");
        let irrefutable =
            (data.variants.len() > 1).then(|| quote!(_ => ::core::option::Option::None,));
        merges.push(quote! {
            #tag => __p::variant(
                #ty,
                slot,
                #make,
                |oneof| match oneof {
                    Self::#ident(#value) => ::core::option::Option::Some(#value),
                    #irrefutable
                },
                cur,
                depth,
                cx,
            ),
        });
        writes.push(quote! {
            Self::#ident(#value) => __p::Ty::put(#ty, #value, #tag, w),
        });
        let (write, few) = match &field.kind {
            Kind::Group(_) => (quote!({}), quote!(false)),
            Kind::Scalar { .. } => (
                quote!(__p::Plain::put_flat(#ty, #value, #tag, w)),
                quote!(true),
            ),
            _ => (
                quote!(__p::Plain::put_flat(#ty, #value, #tag, w)),
                quote!(__p::few(#ty, 1)),
            ),
        };
        flat.push(quote!(Self::#ident(#value) => #write,));
        tiny.push(quote!(Self::#ident(_) => #few,));
        plain &= matches!(field.kind, Kind::Scalar { .. });
    }
    let allow = allow();

    Ok(quote! {
        const _: () = {
            use ::protobuf_tonic::__private as __p;
            use __p::{ForeignKind as _, NativeKind as _};

            #allow
            impl #impl_generics __p::WireOneof for #target #ty_generics #where_clause {
                fn merge<'__a>(
                    slot: &mut ::core::option::Option<Self>,
                    tag: u32,
                    cur: __p::Cur<'__a>,
                    depth: u32,
                    cx: &mut __p::Cx<'__a>,
                ) -> ::core::option::Option<__p::Cur<'__a>> {
                    match tag {
                        #(#merges)*
                        _ => ::core::option::Option::None,
                    }
                }

                fn write(&self, w: &mut __p::Writer<'_>) {
                    match self {
                        #(#writes)*
                    }
                }

                const FLAT: bool = #plain;
                #[inline]
                fn tiny(&self) -> bool {
                    match self {
                        #(#tiny)*
                    }
                }

                #[inline]
                fn write_flat(&self, w: &mut __p::Flat<'_>) {
                    match self {
                        #(#flat)*
                    }
                }
            }
        };
    })
}
