//! `ProtobufCodec` as it was at f34f94cc, kept so that one process can time
//! the adapter before and after a change. Both use the same pbrs crate.
use bytes::Buf;
use pbrs::{ClearAndParse, Parse, Serialize};
use std::marker::PhantomData;
use tonic::{
    Status,
    codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder},
};

pub struct BeforeCodec<E, D>(PhantomData<fn() -> (E, D)>);
impl<E, D> Default for BeforeCodec<E, D> {
    fn default() -> Self {
        Self(PhantomData)
    }
}
impl<E, D> Codec for BeforeCodec<E, D>
where
    E: Serialize + Send + 'static,
    D: Parse + Default + ClearAndParse + Send + 'static,
{
    type Encode = E;
    type Decode = D;
    type Encoder = BeforeEncoder<E>;
    type Decoder = BeforeDecoder<D>;
    fn encoder(&mut self) -> Self::Encoder {
        BeforeEncoder::new()
    }
    fn decoder(&mut self) -> Self::Decoder {
        BeforeDecoder(PhantomData)
    }
}

pub struct BeforeEncoder<T>(PhantomData<fn() -> T>);
impl<T> BeforeEncoder<T> {
    pub fn new() -> Self {
        Self(PhantomData)
    }
}
impl<T: Serialize> Encoder for BeforeEncoder<T> {
    type Item = T;
    type Error = Status;
    fn encode(&mut self, item: T, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        let len = item.serialized_len();
        if len <= 0x7fff_ffff {
            dst.reserve(len);
        }
        Serialize::encode(&item, dst).map_err(|e| Status::internal(e.to_string()))
    }
}

pub struct BeforeDecoder<T>(PhantomData<fn() -> T>);
impl<T: Parse + Default + ClearAndParse> Decoder for BeforeDecoder<T> {
    type Item = T;
    type Error = Status;
    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<T>, Status> {
        let n = src.remaining();
        let bytes = src.copy_to_bytes(n);
        Parse::parse_bytes(bytes)
            .map(Some)
            .map_err(|e| Status::internal(e.to_string()))
    }
}
