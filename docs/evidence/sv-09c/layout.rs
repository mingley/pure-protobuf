use pbrs_grpc::{HelloRequest, Request, Response, Rpc, Status, Streaming};
use std::{future::Future, hint::black_box, mem::size_of};
fn size<F: Future<Output = ()>>(_: impl FnOnce(Rpc) -> F) -> usize {
    size_of::<F>()
}
fn measure<const N: usize>() {
    let unary = size(|rpc| {
        rpc.unary(|r: Request<HelloRequest>| async move {
            let bytes = black_box([0u8; N]);
            std::future::pending::<()>().await;
            black_box(&bytes);
            Ok::<_, Status>(Response::new(r.into_inner()))
        })
    });
    let download = size(|rpc| {
        rpc.server_streaming(|r: Request<HelloRequest>| async move {
            let bytes = black_box([0u8; N]);
            let (tx, out) = Streaming::channel(1);
            tx.send(r.into_inner()).await.unwrap();
            black_box(&bytes);
            Ok::<_, Status>(Response::new(out))
        })
    });
    let bidi = size(|rpc| {
        rpc.bidi_streaming(|r: Request<Streaming<HelloRequest>>| async move {
            let bytes = black_box([0u8; N]);
            std::future::pending::<()>().await;
            black_box(&bytes);
            Ok::<_, Status>(Response::new(r.into_inner()))
        })
    });
    let upload = size(|rpc| {
        rpc.client_streaming(|r: Request<Streaming<HelloRequest>>| async move {
            let bytes = black_box([0u8; N]);
            let out = r.into_inner().message().await?.unwrap();
            black_box(&bytes);
            Ok::<_, Status>(Response::new(out))
        })
    });
    println!(
        r#"{{"bytes":{N},"unary":{unary},"download":{download},"bidi":{bidi},"upload":{upload}}}"#
    );
}
fn main() {
    measure::<0>();
    measure::<512>();
    measure::<1024>();
    measure::<4096>();
    measure::<16384>();
}
