//! One `Method` per codec and shape. Add a codec by adding a `methods!` line.
use crate::{data, pbrs_messages as pbrs_m, prost_messages as prost_m};
use bytes::{Buf, BufMut, Bytes};
use prost::Message as _;
use std::sync::OnceLock;
use tonic::{
    Status,
    codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder},
};

pub trait Method: Send + Sync + 'static {
    const CODEC: &'static str;
    const SHAPE: &'static str;
    /// Replies per call. More than one makes the call server streaming.
    const REPLIES: usize;
    type Request: Send + Sync + 'static;
    type Reply: Send + Sync + 'static;
    type Client: Codec<Encode = Self::Request, Decode = Self::Reply>
        + Default
        + Send
        + Sync
        + 'static;
    type Server: Codec<Encode = Self::Reply, Decode = Self::Request>
        + Default
        + Send
        + Sync
        + 'static;
    fn request(n: u64) -> Self::Request;
    /// Read every request field and build a new reply.
    fn reply(request: &Self::Request, i: usize) -> Self::Reply;
    /// Read every reply field.
    fn read(reply: &Self::Reply) -> u64;
}

macro_rules! methods {
    ($group:ident, $name:literal, $m:ident, $($C:ident)::+) => {
        pub mod $group {
            use super::*;
            methods!(@one Tiny, $name, "tiny", 1, $m, $($C)::+, TinyRequest, TinyReply, tiny_request, tiny_reply, read_tiny);
            methods!(@one Typical, $name, "typical", 1, $m, $($C)::+, Order, Order, order_request, order_reply, read_order);
            methods!(@one List, $name, "list", 1, $m, $($C)::+, ListRequest, ListReply, list_request, list_reply, read_list);
            methods!(@one Packed, $name, "packed", 1, $m, $($C)::+, Samples, Totals, packed_request, packed_reply, read_packed);
            methods!(@one Stream, $name, "stream", 128, $m, $($C)::+, Subscribe, Event, stream_request, stream_reply, read_event);
        }
    };
    (@one $T:ident, $name:literal, $shape:literal, $n:literal, $m:ident, $($C:ident)::+, $Q:ident, $R:ident, $q:ident, $r:ident, $read:ident) => {
        pub struct $T;
        impl Method for $T {
            const CODEC: &'static str = $name;
            const SHAPE: &'static str = $shape;
            const REPLIES: usize = $n;
            type Request = $m::pb::$Q;
            type Reply = $m::pb::$R;
            type Client = $($C)::+<$m::pb::$Q, $m::pb::$R>;
            type Server = $($C)::+<$m::pb::$R, $m::pb::$Q>;
            fn request(n: u64) -> Self::Request { $m::$q(n) }
            fn reply(request: &Self::Request, i: usize) -> Self::Reply { $m::$r(request, i) }
            fn read(reply: &Self::Reply) -> u64 { $m::$read(reply) }
        }
    };
}

use crate::before::BeforeCodec;
use protobuf_tonic::{FastProstCodec, ProtobufCodec};
use tonic_prost::ProstCodec;
methods!(prost_arm, "prost", prost_m, ProstCodec);
// Prost again, to show how far two equal arms drift apart.
methods!(control_arm, "control", prost_m, ProstCodec);
// The same structs as `prost_arm`.
methods!(fast_arm, "fast", prost_m, FastProstCodec);
methods!(pbrs_arm, "pbrs", pbrs_m, ProtobufCodec);
methods!(before_arm, "before", pbrs_m, BeforeCodec);

/// The same bytes with no message at all. This is the floor that no codec
/// can beat, so it shows how much of a call the codec could ever save.
#[derive(Clone, Copy, Default)]
pub struct RawCodec;
impl Codec for RawCodec {
    type Encode = Bytes;
    type Decode = Bytes;
    type Encoder = Self;
    type Decoder = Self;
    fn encoder(&mut self) -> Self {
        Self
    }
    fn decoder(&mut self) -> Self {
        Self
    }
}
impl Encoder for RawCodec {
    type Item = Bytes;
    type Error = Status;
    fn encode(&mut self, item: Bytes, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        dst.reserve(item.len());
        dst.put_slice(&item);
        Ok(())
    }
}
impl Decoder for RawCodec {
    type Item = Bytes;
    type Error = Status;
    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<Bytes>, Status> {
        Ok(Some(src.copy_to_bytes(src.remaining())))
    }
}

pub mod raw_arm {
    use super::*;
    macro_rules! raw {
        ($($T:ident)+) => {$(
            pub struct $T;
            impl Method for $T {
                const CODEC: &'static str = "raw";
                const SHAPE: &'static str = prost_arm::$T::SHAPE;
                const REPLIES: usize = prost_arm::$T::REPLIES;
                type Request = Bytes;
                type Reply = Bytes;
                type Client = RawCodec;
                type Server = RawCodec;
                fn request(_: u64) -> Bytes {
                    static WIRE: OnceLock<Bytes> = OnceLock::new();
                    WIRE.get_or_init(|| prost_arm::$T::request(1).encode_to_vec().into()).clone()
                }
                fn reply(_: &Bytes, _: usize) -> Bytes {
                    static WIRE: OnceLock<Bytes> = OnceLock::new();
                    WIRE.get_or_init(|| {
                        let request = prost_arm::$T::request(1);
                        prost_arm::$T::reply(&request, 1).encode_to_vec().into()
                    })
                    .clone()
                }
                fn read(reply: &Bytes) -> u64 { data::touch(reply) }
            }
        )+};
    }
    raw!(Tiny Typical List Packed Stream);
}

/// Call `$go::<M>($args)` for every codec and shape.
#[macro_export]
macro_rules! for_each_method {
    ($go:ident $args:tt) => {
        $crate::for_each_method!(@arms $go $args; prost_arm control_arm fast_arm pbrs_arm before_arm raw_arm)
    };
    (@arms $go:ident $args:tt; $($arm:ident)+) => {$(
        $crate::for_each_method!(@one $go $args; $arm; Tiny Typical List Packed Stream);
    )+};
    (@one $go:ident $args:tt; $arm:ident; $($T:ident)+) => {$(
        $go::<$crate::arms::$arm::$T> $args;
    )+};
}
