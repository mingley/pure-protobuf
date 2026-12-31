//! Codec work alone, through the `EncodeBody` and `Streaming` types that
//! Tonic's client and server use, with no socket or HTTP/2.
use crate::{arms::Method, for_each_method};
use bytes::{Bytes, BytesMut};
use std::{
    convert::Infallible,
    hint::black_box,
    pin::Pin,
    task::{Context, Poll, Waker},
    time::Instant,
};
use tonic::{
    Status,
    codec::{Codec, EncodeBody, Streaming},
    codegen::Body,
};

/// A request or response body that is already in memory.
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

/// Drive an encoder to the end and pass each data frame to `sink`.
fn drain<B>(body: B, mut sink: impl FnMut(Bytes))
where
    B: Body<Data = Bytes, Error = Status>,
{
    let mut body = std::pin::pin!(body);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        match body.as_mut().poll_frame(&mut cx) {
            Poll::Ready(Some(Ok(frame))) => {
                if let Ok(data) = frame.into_data() {
                    sink(data);
                }
            }
            Poll::Ready(None) => return,
            Poll::Ready(Some(Err(status))) => panic!("encode: {status}"),
            Poll::Pending => panic!("an in-memory body never waits"),
        }
    }
}

fn receive<C: Codec>(mut codec: C, wire: Bytes, mut each: impl FnMut(C::Decode)) {
    let mut stream = Streaming::new_request(codec.decoder(), Wire(Some(wire)), None, None);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        let mut next = std::pin::pin!(stream.message());
        match std::future::Future::poll(next.as_mut(), &mut cx) {
            Poll::Ready(Ok(Some(message))) => each(message),
            Poll::Ready(Ok(None)) => return,
            Poll::Ready(Err(status)) => panic!("decode: {status}"),
            Poll::Pending => panic!("an in-memory body never waits"),
        }
    }
}

fn send_request<M: Method>(n: u64, sink: impl FnMut(Bytes)) {
    let source = tokio_stream::once(Ok(M::request(n)));
    drain(
        EncodeBody::new_client(M::Client::default().encoder(), source, None, None),
        sink,
    );
}

/// What a server does per call: decode, read, build, encode.
fn serve<M: Method>(wire: Bytes, mut sink: impl FnMut(Bytes)) {
    let mut request = None;
    receive(M::Server::default(), wire, |r| request = Some(r));
    let request = request.expect("one request");
    let source = tokio_stream::iter((0..M::REPLIES).map(move |i| Ok(M::reply(&request, i))));
    drain(
        EncodeBody::new_server(
            M::Server::default().encoder(),
            source,
            None,
            Default::default(),
            None,
        ),
        &mut sink,
    );
}

fn reply_wire<M: Method>(n: u64) -> Bytes {
    let mut request = BytesMut::new();
    send_request::<M>(n, |b| request.extend_from_slice(&b));
    let mut reply = BytesMut::new();
    serve::<M>(request.freeze(), |b| reply.extend_from_slice(&b));
    reply.freeze()
}

pub const STEPS: [&str; 6] = [
    "request_build_encode",
    "request_decode",
    "server",
    "reply_build",
    "reply_build_encode",
    "reply_decode_read",
];

pub fn run_step<M: Method>(step: &str, iterations: u64) {
    let mut request = BytesMut::new();
    send_request::<M>(1, |b| request.extend_from_slice(&b));
    let request = request.freeze();
    let reply = reply_wire::<M>(1);
    let typed = M::request(1);
    // Each step has its own loop, so the step name costs nothing per call.
    macro_rules! repeat {
        ($n:ident => $body:expr) => {
            for $n in 0..iterations {
                $body
            }
        };
    }
    match step {
        "request_build_encode" => repeat!(n => send_request::<M>(n, |b| drop(black_box(b)))),
        "request_decode" => repeat!(_n => {
            receive(M::Server::default(), request.clone(), |r| drop(black_box(r)));
        }),
        "server" => repeat!(_n => serve::<M>(request.clone(), |b| drop(black_box(b)))),
        "reply_build" => repeat!(_n => for i in 0..M::REPLIES {
            drop(black_box(M::reply(black_box(&typed), i)));
        }),
        "reply_build_encode" => repeat!(_n => {
            let replies = (0..M::REPLIES).map(|i| Ok(M::reply(black_box(&typed), i)));
            drain(
                EncodeBody::new_server(
                    M::Server::default().encoder(),
                    tokio_stream::iter(replies),
                    None,
                    Default::default(),
                    None,
                ),
                |b| drop(black_box(b)),
            );
        }),
        "reply_decode_read" => repeat!(_n => {
            let mut sum = 0;
            receive(M::Client::default(), reply.clone(), |r| sum += M::read(&r));
            black_box(sum);
        }),
        _ => panic!("unknown step {step}"),
    }
}

struct Timed {
    shape: &'static str,
    codec: &'static str,
    step: &'static str,
    run: fn(&str, u64),
    iterations: u64,
    nanos: Vec<f64>,
}

fn collect<M: Method>(out: &mut Vec<Timed>, keep: &dyn Fn(&str, &str, &str) -> bool) {
    for step in STEPS {
        if keep(M::CODEC, M::SHAPE, step) {
            out.push(Timed {
                shape: M::SHAPE,
                codec: M::CODEC,
                step,
                run: run_step::<M>,
                iterations: 0,
                nanos: Vec::new(),
            });
        }
    }
}

/// Interleave short blocks of every kept cell and print the medians.
pub fn run(blocks: usize, block_ms: u64, keep: &dyn Fn(&str, &str, &str) -> bool) {
    let mut cells = Vec::new();
    for_each_method!(collect(&mut cells, keep));
    // Put the codecs of one step next to each other in time.
    cells.sort_by_key(|c: &Timed| (c.shape, c.step));
    for cell in &mut cells {
        let mut n = 16;
        loop {
            let start = Instant::now();
            (cell.run)(cell.step, n);
            let took = start.elapsed().as_nanos() as u64;
            if took > 1_000_000 {
                cell.iterations = (n * block_ms * 1_000_000 / took).max(1);
                break;
            }
            n *= 2;
        }
    }
    for block in 0..blocks {
        let count = cells.len();
        for i in 0..count {
            let i = if block % 2 == 0 { i } else { count - 1 - i };
            let Some(cell) = cells.get_mut(i) else {
                continue;
            };
            let start = Instant::now();
            (cell.run)(cell.step, cell.iterations);
            let ns = start.elapsed().as_nanos() as f64 / cell.iterations as f64;
            cell.nanos.push(ns);
        }
    }
    println!("shape,step,codec,median_ns,min_ns,max_ns,blocks");
    for cell in &mut cells {
        cell.nanos.sort_by(f64::total_cmp);
        println!(
            "{},{},{},{:.1},{:.1},{:.1},{}",
            cell.shape,
            cell.step,
            cell.codec,
            cell.nanos[cell.nanos.len() / 2],
            cell.nanos[0],
            cell.nanos[cell.nanos.len() - 1],
            cell.nanos.len()
        );
    }
}
