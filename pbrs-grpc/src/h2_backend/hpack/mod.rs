mod decoder;
mod encoder;
pub(crate) mod header;
pub(crate) mod huffman;
mod table;

// The registry archive excludes HPACK fixtures. This external-data/fuzz
// suite stays in the provenance snapshot and is not qualified here.
// Ordinary self-contained upstream unit tests remain enabled.
#[cfg(any())]
mod test;

pub(crate) use self::decoder::BlockKind;
pub use self::decoder::{Decoder, DecoderError, NeedMore, SavedHeaders, cacheable_block};
pub use self::encoder::Encoder;
#[cfg(test)]
pub(crate) use self::encoder::encode_int;
pub use self::header::{BytesStr, Header};
