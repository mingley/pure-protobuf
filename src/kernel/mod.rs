//! A message kernel with fixed field offsets.
//!
//! Off by default, behind the `fixed-kernel` feature. Nothing here knows about
//! the v4 traits. A facade builds those from the functions of these modules.
//!
//! | Module | Holds |
//! |---|---|
//! | [`block`] | memory: one block per message, chunks when it grows |
//! | [`table`] | the description of a message type, as a static |
//! | [`spec`] | the same description built while the program runs |
//! | [`node`] | the layout of a message, and access to single fields |
//! | [`list`] | changes of repeated fields, and lists of strings |
//! | [`map`] | map fields |
//! | [`extension`] | typed extensions and MessageSet |
//! | [`copy`] | walks over whole trees: copy, compact, measure, check |
//! | [`merge`] | two messages of one type to one |
//! | [`take`] | moves the content of a message to another |
//! | [`parse`] | wire bytes to a tree |
//! | [`encode`] | a tree to wire bytes, driven by the table |
//! | [`output`] | the writer that generated encoders use too |
//! | [`owned`] | the owner of a message: tiny input, clone, first change, free |
//!
//! # Rules that hold everywhere
//!
//! - A block is written by one owner only. Shared blocks (`refs > 1`) are
//!   read. The index of a map is the one thing that a reader adds. The first change of a shared message copies it.
//! - Presence gates every other read of a node. A field without its presence
//!   bit is uninitialized memory.
//! - `Node::src` is the message's body on the wire, or null. Every change sets
//!   it to null in the changed message and in all its parents. The parser does
//!   the same where the input is not in the form that the encoder writes, apart
//!   from the order of fields: see `parse::canonical`. Encoding copies a body
//!   that is still there.
//! - A string with capacity 0 points into input. It is never written to.
//! - Copying 32 bytes from the start of any string or body of at most 32 bytes
//!   stays inside readable memory ([`block::SLACK`]).
//! - Memory grows only through [`block::Header::grow`]. While parsing, that
//!   function counts against a budget and reports failure.
#![allow(
    clippy::missing_safety_doc,
    clippy::too_many_arguments,
    reason = "engine internals: each module states its contract once at the top"
)]

pub mod block;
pub mod copy;
pub mod encode;
pub mod extension;
mod index;
pub mod list;
pub mod map;
pub mod merge;
pub mod node;
pub mod output;
pub mod owned;
mod packed;
pub mod parse;
pub mod spec;
pub mod table;
pub mod take;

#[cfg(test)]
pub mod tests;
#[cfg(all(fuzzing, not(test)))]
pub mod tests;

/// Messages and groups may nest this deep below the root.
pub const DEPTH: usize = crate::RECURSION_LIMIT as usize;
/// Longest message, string or packed list, as in every protobuf runtime.
pub const MAX_LEN: usize = i32::MAX as usize;

/// Why a message could not be read or written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The input is not valid for this message type.
    Malformed,
    /// The message would hold more memory than the budget allows.
    Memory,
    /// A required field is missing.
    Incomplete,
    /// Messages nest deeper than [`DEPTH`].
    Depth,
    /// The output would be longer than [`MAX_LEN`].
    TooLong,
}
