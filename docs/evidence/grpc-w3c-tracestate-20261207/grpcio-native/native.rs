use opentelemetry::Context;
use opentelemetry::trace::{SpanBuilder, SpanContext, TraceContextExt, Tracer, noop::NoopSpan};
use pbrs_grpc::hello::{Greeter, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::otel::trace::ServerTracing;
use pbrs_grpc::{Request, Response, Router, Status};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Option<SpanContext>>>);

impl Tracer for Capture {
    type Span = NoopSpan;

    fn build_with_context(&self, _: SpanBuilder, parent: &Context) -> Self::Span {
        let new = parent.span().span_context().clone();
        // This fixture sends one request at a time and expects one server span per call.
        assert!(self.0.lock().unwrap().replace(new).is_none());
        NoopSpan::DEFAULT
    }
}

struct Echo(Capture);

impl Greeter for Echo {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let parent = self
            .0
            .0
            .lock()
            .unwrap()
            .take()
            .expect("ServerTracing parent");
        assert!(parent.is_valid() && parent.is_remote() && parent.is_sampled());
        let fields = request.metadata().get_all("tracestate").collect::<Vec<_>>();
        let mut parts = vec![
            request.get_ref().name().to_str().unwrap().to_owned(),
            parent.trace_id().to_string(),
            parent.span_id().to_string(),
            parent.trace_state().header(),
            fields.len().to_string(),
        ];
        parts.extend(fields.into_iter().map(str::to_owned));
        let mut reply = HelloReply::new();
        reply.set_message(parts.join("\n"));
        Ok(Response::new(reply))
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    println!("{}", listener.local_addr().unwrap());
    io::stdout().flush().unwrap();
    let (stop, shutdown) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        io::stdin().read_line(&mut String::new()).unwrap();
        let _ = stop.send(());
    });
    let capture = Capture::default();
    Router::new()
        .add_service(GreeterServer::new(Echo(capture.clone())))
        .intercept(ServerTracing::new(capture))
        .serve_with_shutdown(listener, async {
            let _ = shutdown.await;
        })
        .await
        .unwrap();
}
