// Written against tonic-prost-build and included for both generators. Only the
// helpers next to each `include!` know the message API.
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use tokio_stream::{Stream, StreamExt};
use tonic::codec::CompressionEncoding;
use tonic::server::NamedService;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::{Channel, Endpoint, Server};
use tonic::{Code, Request, Response, Status, Streaming};

use pb::acme::common::v1::Money;
use pb::acme::orders::v1::http_echo_client::HttpEchoClient;
use pb::acme::orders::v1::http_echo_server::{HttpEcho, HttpEchoServer};
use pb::acme::orders::v1::order_service_client::OrderServiceClient;
use pb::acme::orders::v1::order_service_server::{self, OrderService, OrderServiceServer};
use pb::acme::orders::v1::{GetOrderRequest, Order};

type BoxStream<T> = Pin<Box<dyn Stream<Item = Result<T, Status>> + Send>>;

#[derive(Debug, Default)]
pub struct Orders {
    calls: AtomicU32,
}

#[tonic::async_trait]
impl OrderService for Orders {
    async fn get_order(&self, r: Request<GetOrderRequest>) -> Result<Response<Order>, Status> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let mut response = Response::new(order(&requested(r.get_ref())));
        response
            .metadata_mut()
            .insert("x-kept", "1".parse().unwrap());
        Ok(response)
    }

    type ListOrdersStream = BoxStream<Order>;

    async fn list_orders(
        &self,
        r: Request<GetOrderRequest>,
    ) -> Result<Response<Self::ListOrdersStream>, Status> {
        let id = requested(&r.into_inner());
        let orders = (0..3).map(move |i| Ok(order(&format!("{id}{i}"))));
        Ok(Response::new(Box::pin(tokio_stream::iter(orders))))
    }

    async fn upload_orders(&self, r: Request<Streaming<Order>>) -> Result<Response<()>, Status> {
        let mut orders = r.into_inner();
        while let Some(order) = orders.message().await? {
            assert!(id(&order).starts_with("up"));
            self.calls.fetch_add(1, Ordering::Relaxed);
        }
        Ok(Response::new(()))
    }

    type TrackStream = BoxStream<Order>;

    async fn track(
        &self,
        r: Request<Streaming<GetOrderRequest>>,
    ) -> Result<Response<Self::TrackStream>, Status> {
        let orders = r.into_inner().map(|r| r.map(|r| order(&requested(&r))));
        Ok(Response::new(Box::pin(orders)))
    }

    async fn ping(&self, r: Request<()>) -> Result<Response<()>, Status> {
        let mut response = Response::new(());
        let sent = r.metadata().get("x-sent").cloned();
        response.metadata_mut().insert("x-kept", sent.unwrap());
        Ok(response)
    }

    async fn total(&self, _: Request<()>) -> Result<Response<Money>, Status> {
        Ok(Response::new(money(i64::from(
            self.calls.load(Ordering::Relaxed),
        ))))
    }
}

pub struct Echo;

#[tonic::async_trait]
impl HttpEcho for Echo {
    async fn get_url(&self, r: Request<GetOrderRequest>) -> Result<Response<Order>, Status> {
        Ok(Response::new(order(&requested(r.get_ref()))))
    }
    async fn r#type(&self, r: Request<GetOrderRequest>) -> Result<Response<Order>, Status> {
        Ok(Response::new(order(&requested(r.get_ref()))))
    }
}

/// Leaves every method but one to the generated defaults.
#[derive(Debug)]
pub struct Partial;

#[tonic::async_trait]
impl defaults::acme::orders::v1::order_service_server::OrderService for Partial {
    async fn ping(self: Arc<Self>, _: Request<()>) -> Result<Response<()>, Status> {
        Ok(Response::new(()))
    }
}

fn auth(r: Request<()>) -> Result<Request<()>, Status> {
    match r.metadata().get("authorization") {
        Some(token) if token == "Bearer t" => Ok(r),
        _ => Err(Status::unauthenticated("no token")),
    }
}

fn sign(mut r: Request<()>) -> Result<Request<()>, Status> {
    // The client names the method for its interceptors.
    let method = r.extensions().get::<tonic::GrpcMethod<'_>>().unwrap();
    assert_eq!(method.service(), order_service_server::SERVICE_NAME);
    r.metadata_mut()
        .insert("authorization", "Bearer t".parse().unwrap());
    Ok(r)
}

type Interceptor = fn(Request<()>) -> Result<Request<()>, Status>;

/// A client type that the application spells out.
pub type SignedClient = OrderServiceClient<InterceptedService<Channel, Interceptor>>;

#[tokio::test]
async fn runs() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
        order_service_server::SERVICE_NAME,
        "acme.orders.v1.OrderService"
    );
    assert_eq!(
        OrderServiceServer::<Orders>::NAME,
        "acme.orders.v1.OrderService"
    );
    assert_eq!(HttpEchoServer::<Echo>::NAME, "acme.orders.v1.HTTPEcho");

    let orders = Arc::new(Orders::default());
    let service = OrderServiceServer::from_arc(orders.clone())
        .accept_compressed(CompressionEncoding::Gzip)
        .send_compressed(CompressionEncoding::Gzip)
        .max_decoding_message_size(1024)
        .max_encoding_message_size(1024 * 1024);
    assert!(format!("{service:?}").starts_with("OrderServiceServer"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(
        Server::builder()
            .add_service(InterceptedService::new(service, auth as Interceptor))
            .add_service(HttpEchoServer::new(Echo))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)),
    );

    let mut anonymous = OrderServiceClient::connect(url.clone()).await?;
    let status = anonymous.get_order(request("a")).await.unwrap_err();
    assert_eq!(status.code(), Code::Unauthenticated);

    let channel = Endpoint::from_shared(url.clone())?.connect().await?;
    let _: OrderServiceClient<Channel> =
        OrderServiceClient::with_origin(channel.clone(), url.parse()?);
    let mut client: SignedClient =
        OrderServiceClient::with_interceptor(channel.clone(), sign as Interceptor)
            .send_compressed(CompressionEncoding::Gzip)
            .accept_compressed(CompressionEncoding::Gzip)
            .max_decoding_message_size(1024 * 1024)
            .max_encoding_message_size(1024 * 1024);

    // A bare message and a `Request` both work.
    assert_eq!(id(client.get_order(request("a")).await?.get_ref()), "a");
    let response = client.get_order(Request::new(request("b"))).await?;
    assert_eq!(response.metadata().get("x-kept").unwrap(), "1");
    let status = client
        .get_order(request(&"x".repeat(2000)))
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::ResourceExhausted);

    let listed: Vec<_> = client
        .list_orders(request("o"))
        .await?
        .into_inner()
        .collect()
        .await;
    let listed: Vec<_> = listed
        .into_iter()
        .map(|order| id(&order.unwrap()))
        .collect();
    assert_eq!(listed, ["o0", "o1", "o2"]);

    let uploads = tokio_stream::iter([order("up1"), order("up2")]);
    client.upload_orders(uploads).await?.into_inner();

    let requests = Request::new(tokio_stream::iter([request("x"), request("y")]));
    let mut tracked = client.track(requests).await?.into_inner();
    let mut ids = String::new();
    while let Some(order) = tracked.message().await? {
        ids += &id(&order);
    }
    assert_eq!(ids, "xy");

    // `Empty` is `()`, and its metadata survives.
    let mut ping = Request::new(());
    ping.metadata_mut().insert("x-sent", "2".parse()?);
    assert_eq!(
        client.ping(ping).await?.metadata().get("x-kept").unwrap(),
        "2"
    );
    assert_eq!(units(client.total(()).await?.get_ref()), 4);
    assert_eq!(orders.calls.load(Ordering::Relaxed), 4);

    let mut echo = HttpEchoClient::new(channel);
    assert_eq!(id(echo.get_url(request("u")).await?.get_ref()), "u");
    assert_eq!(id(echo.r#type(request("t")).await?.get_ref()), "t");
    server.abort();
    Ok(())
}

#[tokio::test]
async fn default_methods_are_unimplemented() {
    use defaults::acme::orders::v1::order_service_client::OrderServiceClient;
    use defaults::acme::orders::v1::order_service_server::OrderServiceServer;
    let mut client = OrderServiceClient::new(OrderServiceServer::new(Partial));
    client.ping(()).await.unwrap();
    assert_eq!(
        client.total(()).await.unwrap_err().code(),
        Code::Unimplemented
    );
    let requests = tokio_stream::iter(Vec::new());
    assert_eq!(
        client.track(requests).await.unwrap_err().code(),
        Code::Unimplemented
    );
}
