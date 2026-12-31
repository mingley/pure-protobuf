//! Time the adapter before and after on Google-generated kernel messages and
//! on dynamic messages. Prints medians and quartiles of 21 blocks each.
#[path = "../../../../../rpc-bench/tonic-codec/src/before.rs"]
mod before;

use before::BeforeCodec;
use bytes::Bytes;
use pbrs::{ClearAndParse, DescriptorPool, DynamicMessage, Parse, Serialize};
use protobuf_tonic::ProtobufCodec;
use rust_out_person::{Address, Person};
use std::{
    convert::Infallible,
    future::Future,
    hint::black_box,
    pin::{Pin, pin},
    task::{Context, Poll, Waker},
    time::Instant,
};
use tonic::{
    codec::{Codec, EncodeBody, Streaming},
    codegen::Body,
};

trait Message: Serialize + Parse + Default + ClearAndParse + Clone + Send + 'static {}
impl<T: Serialize + Parse + Default + ClearAndParse + Clone + Send + 'static> Message for T {}

struct Wire(Option<Bytes>);
impl Body for Wire {
    type Data = Bytes;
    type Error = Infallible;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, Infallible>>> {
        Poll::Ready(self.0.take().map(|b| Ok(http_body::Frame::data(b))))
    }
}

fn encode<C: Codec<Encode: Clone>>(mut codec: C, message: &C::Encode) {
    let source = tokio_stream::once(Ok(message.clone()));
    let mut body = pin!(EncodeBody::new_client(codec.encoder(), source, None, None));
    let mut cx = Context::from_waker(Waker::noop());
    while let Poll::Ready(Some(frame)) = body.as_mut().poll_frame(&mut cx) {
        drop(black_box(frame.unwrap()));
    }
}

fn decode<C: Codec>(mut codec: C, wire: &Bytes) {
    let body = Wire(Some(wire.clone()));
    let mut stream = Streaming::new_request(codec.decoder(), body, None, None);
    let mut cx = Context::from_waker(Waker::noop());
    match pin!(stream.message()).poll(&mut cx) {
        Poll::Ready(Ok(Some(message))) => drop(black_box(message)),
        _ => panic!("no message"),
    }
}

fn compare(name: &str, bytes: usize, calls: u32, arms: [&dyn Fn(); 2]) {
    let mut times = [Vec::new(), Vec::new()];
    for block in 0..42 {
        let arm = (block + block / 2) % 2;
        let start = Instant::now();
        for _ in 0..calls {
            arms[arm]();
        }
        times[arm].push(start.elapsed().as_nanos() as f64 / f64::from(calls));
    }
    for t in &mut times {
        t.sort_by(f64::total_cmp);
    }
    let [b, a] = times.map(|t| format!("{:.0} [{:.0}-{:.0}]", t[10], t[5], t[15]));
    println!("{name},{bytes},{b},{a}");
}

fn measure<M: Message>(name: &str, message: &M) {
    let payload = message.serialize().unwrap();
    let calls = (4_000_000 / (payload.len() + 200)) as u32;
    let mut wire = vec![0];
    wire.extend((payload.len() as u32).to_be_bytes());
    wire.extend(&payload);
    let wire = Bytes::from(wire);
    compare(&format!("{name} encode"), payload.len(), calls, [
        &|| encode(BeforeCodec::<M, M>::default(), message),
        &|| encode(ProtobufCodec::<M, M>::new(), message),
    ]);
    compare(&format!("{name} decode"), payload.len(), calls, [
        &|| decode(BeforeCodec::<M, M>::default(), &wire),
        &|| decode(ProtobufCodec::<M, M>::new(), &wire),
    ]);
}

/// The codec needs `Default`, which a dynamic message cannot offer without a
/// schema, so only its encoder is timed.
fn measure_dynamic(message: &DynamicMessage) {
    fn encode<E: tonic::codec::Encoder<Item = DynamicMessage, Error = tonic::Status>>(
        encoder: E,
        message: &DynamicMessage,
    ) {
        let source = tokio_stream::once(Ok(message.clone()));
        let mut body = pin!(EncodeBody::new_client(encoder, source, None, None));
        let mut cx = Context::from_waker(Waker::noop());
        while let Poll::Ready(Some(frame)) = body.as_mut().poll_frame(&mut cx) {
            drop(black_box(frame.unwrap()));
        }
    }
    let bytes = message.serialized_len();
    compare("dynamic encode", bytes, (2_000_000 / (bytes + 200)) as u32, [
        &|| encode(before::BeforeEncoder::new(), message),
        &|| encode(protobuf_tonic::ProtobufEncoder::new(Default::default()), message),
    ]);
}

fn main() {
    let schema = std::fs::read(std::env::args().nth(1).expect("descriptor set")).unwrap();
    let pool = DescriptorPool::from_file_descriptor_set(&schema).unwrap();
    println!("case,bytes,before ns [quartiles],after ns [quartiles]");
    for tags in [4, 64, 4000] {
        let mut person = Person::new();
        person.set_id(7);
        person.set_name("Ada Lovelace");
        person.set_email("ada@example.com");
        for i in 0..tags {
            person.tags_mut().push(format!("tag number {i}"));
        }
        let mut address = Address::new();
        address.set_city("London");
        person.set_address(address);
        measure("kernel", &person);
        let descriptor = pool.get_message("example.Person").unwrap().clone();
        let mut dynamic = DynamicMessage::new(descriptor);
        dynamic.clear_and_parse(&person.serialize().unwrap()).unwrap();
        measure_dynamic(&dynamic);
    }
}
