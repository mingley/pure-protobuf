//! Official `protoc --rust_out` (4.35.1-release, kernel=upb) for proto/person.proto
//! linked against pbrs as `protobuf` after preparing the proxy lifetimes.
//!
//! A borrowed proxy cannot give away a longer-lived mutable handle.
//!
//! ```compile_fail
//! use rust_out_person::PersonMut;
//! fn extend<'a>(person: &mut PersonMut<'a>) -> PersonMut<'a> {
//!     person.as_message_mut_inner(pbrs::__internal::Private).into()
//! }
//! ```
//!
//! Consuming a proxy can transfer its full lifetime to a view.
//!
//! ```
//! use pbrs::IntoView;
//! use rust_out_person::{PersonMut, PersonView};
//! fn freeze<'a>(person: PersonMut<'a>) -> PersonView<'a> {
//!     person.into_view()
//! }
//! ```

extern crate pbrs as protobuf;

#[allow(nonstandard_style, unused, unreachable_pub, clippy::all)]
mod internal_do_not_use_person {
    include!(concat!(env!("OUT_DIR"), "/person.u.pb.rs"));
}

pub use internal_do_not_use_person::*;
