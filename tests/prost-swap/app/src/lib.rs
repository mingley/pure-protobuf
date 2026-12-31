//! An ordinary Tonic and Prost application. `app-prost` and `app-fast` compile
//! this file unchanged. Only their build scripts and dependencies differ.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::pin::Pin;

use pb::orders_client::OrdersClient;
use pb::orders_server::{Orders, OrdersServer};
use pb::{ImportSummary, Item, Order, Priority, Receipt, Transfer, WatchRequest, order::Payment};
use prost::Message;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::{Stream, StreamExt};
use tonic::codec::CompressionEncoding;
use tonic::metadata::MetadataValue;
use tonic::transport::{Channel, Server};
use tonic::{Request, Response, Status, Streaming};
use tonic_health::pb::HealthCheckRequest;
use tonic_health::pb::health_client::HealthClient;
use tonic_reflection::pb::v1::ServerReflectionRequest;
use tonic_reflection::pb::v1::server_reflection_client::ServerReflectionClient;
use tonic_reflection::pb::v1::server_reflection_request::MessageRequest;
use tonic_reflection::pb::v1::server_reflection_response::MessageResponse;

pub mod pb {
    tonic::include_proto!("app.v1");
    pub const FILE_DESCRIPTOR_SET: &[u8] = tonic::include_file_descriptor_set!("app");
}

type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Default)]
struct Shop;

fn total(order: &Order) -> f64 {
    order
        .items
        .iter()
        .map(|item| f64::from(item.count) * item.price)
        .sum()
}

fn receipt(order: Order) -> Result<Receipt, Status> {
    if order.id.is_empty() {
        return Err(Status::invalid_argument("an order needs an id"));
    }
    Ok(Receipt {
        order_id: order.id.clone(),
        total: total(&order),
        order: Some(order),
    })
}

#[tonic::async_trait]
impl Orders for Shop {
    type WatchStream = Pin<Box<dyn Stream<Item = Result<Receipt, Status>> + Send>>;
    type NegotiateStream = Pin<Box<dyn Stream<Item = Result<Receipt, Status>> + Send>>;

    async fn place(&self, request: Request<Order>) -> Result<Response<Receipt>, Status> {
        receipt(request.into_inner()).map(Response::new)
    }

    async fn watch(
        &self,
        request: Request<WatchRequest>,
    ) -> Result<Response<Self::WatchStream>, Status> {
        let WatchRequest { id, updates } = request.into_inner();
        let receipts = (0..updates).map(move |n| {
            Ok(Receipt {
                order_id: format!("{id}/{n}"),
                total: n.into(),
                ..Default::default()
            })
        });
        Ok(Response::new(Box::pin(tokio_stream::iter(receipts))))
    }

    async fn import(
        &self,
        request: Request<Streaming<Order>>,
    ) -> Result<Response<ImportSummary>, Status> {
        let mut orders = request.into_inner();
        let mut summary = ImportSummary::default();
        while let Some(order) = orders.message().await? {
            summary.orders += 1;
            summary.items += order.items.len() as u64;
        }
        Ok(Response::new(summary))
    }

    async fn negotiate(
        &self,
        request: Request<Streaming<Order>>,
    ) -> Result<Response<Self::NegotiateStream>, Status> {
        let replies = request.into_inner().map(|order| receipt(order?));
        Ok(Response::new(Box::pin(replies)))
    }

    async fn uptime(&self, _: Request<()>) -> Result<Response<prost_types::Duration>, Status> {
        Ok(Response::new(prost_types::Duration {
            seconds: 90,
            nanos: 5,
        }))
    }
}

#[allow(
    clippy::result_large_err,
    reason = "the signature Tonic's interceptors have"
)]
fn authorize(request: Request<()>) -> Result<Request<()>, Status> {
    match request.metadata().get("authorization") {
        Some(token) if token == "Bearer let-me-in" => Ok(request),
        _ => Err(Status::unauthenticated("missing token")),
    }
}

/// Serves the shop, health and reflection on a free port.
pub async fn serve() -> Result<SocketAddr, Error> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let shop = OrdersServer::new(Shop)
        .send_compressed(CompressionEncoding::Gzip)
        .accept_compressed(CompressionEncoding::Gzip);
    let (health, health_service) = tonic_health::server::health_reporter();
    health.set_serving::<OrdersServer<Shop>>().await;
    let reflection = tonic_reflection::server::Builder::configure()
        .register_encoded_file_descriptor_set(pb::FILE_DESCRIPTOR_SET)
        .build_v1()?;
    tokio::spawn(
        Server::builder()
            .add_service(tonic::service::interceptor::InterceptedService::new(
                shop, authorize,
            ))
            .add_service(health_service)
            .add_service(reflection)
            .serve_with_incoming(TcpListenerStream::new(listener)),
    );
    Ok(address)
}

fn order(id: &str, items: u32) -> Order {
    Order {
        id: id.to_owned(),
        items: (0..items)
            .map(|n| Item {
                sku: format!("sku-{n}"),
                count: n + 1,
                price: 2.5,
                serials: vec![i64::from(n), -1, i64::MAX],
            })
            .collect(),
        priority: Priority::High.into(),
        notes: HashMap::from([("gift".to_owned(), "yes".to_owned())]),
        coupon: Some(String::new()),
        signature: vec![0, 159, 146, 150].into(),
        placed: Some(prost_types::Timestamp {
            seconds: 1_700_000_000,
            nanos: 1,
        }),
        payment: Some(Payment::Transfer(Transfer {
            bank: "Bank".to_owned(),
            account: u64::MAX,
        })),
    }
}

/// Makes every kind of call and describes each reply.
pub async fn call(address: SocketAddr, gzip: bool) -> Result<Vec<String>, Error> {
    let channel = Channel::from_shared(format!("http://{address}"))?
        .connect()
        .await?;
    let token: MetadataValue<_> = "Bearer let-me-in".parse()?;
    let mut client =
        OrdersClient::with_interceptor(channel.clone(), move |mut request: Request<()>| {
            request
                .metadata_mut()
                .insert("authorization", token.clone());
            Ok(request)
        });
    if gzip {
        client = client
            .send_compressed(CompressionEncoding::Gzip)
            .accept_compressed(CompressionEncoding::Gzip);
    }
    let mut log = Vec::new();

    let placed = client.place(order("unary", 3)).await?;
    log.push(format!(
        "encoding {:?}",
        placed.metadata().get("grpc-encoding")
    ));
    let placed = placed.into_inner();
    let sent = placed.order.as_ref().ok_or("no order")?;
    assert_eq!(*sent, order("unary", 3));
    assert_eq!(sent.priority(), Priority::High);
    log.push(format!("place {placed:?} {} bytes", placed.encoded_len()));

    let large = client.place(order("large", 5_000)).await?.into_inner();
    log.push(format!(
        "large {} in {} bytes",
        large.total,
        large.encoded_len()
    ));
    log.push(format!(
        "empty {:?}",
        client.place(Order::default()).await.map_err(|s| s.code())
    ));

    let mut updates = client
        .watch(WatchRequest {
            id: "watch".to_owned(),
            updates: 4,
        })
        .await?
        .into_inner();
    while let Some(update) = updates.message().await? {
        log.push(format!("watch {update:?}"));
    }

    let orders = (0..20).map(|n| order("import", n));
    let summary = client
        .import(tokio_stream::iter(orders))
        .await?
        .into_inner();
    log.push(format!("import {summary:?}"));

    let orders = ["a", "b", "", "never read"].map(|id| order(id, 1));
    let mut replies = client
        .negotiate(tokio_stream::iter(orders))
        .await?
        .into_inner();
    while let Some(reply) = replies.next().await {
        log.push(format!(
            "negotiate {:?}",
            reply.map_err(|status| status.code())
        ));
    }

    log.push(format!(
        "uptime {:?}",
        client.uptime(()).await?.into_inner()
    ));

    let anonymous = OrdersClient::new(channel.clone())
        .place(order("no token", 1))
        .await;
    log.push(format!(
        "anonymous {:?}",
        anonymous.map_err(|status| status.code())
    ));

    let request = HealthCheckRequest {
        service: "app.v1.Orders".to_owned(),
    };
    let health = HealthClient::new(channel.clone())
        .check(request)
        .await?
        .into_inner();
    log.push(format!("health {health:?}"));

    let request = ServerReflectionRequest {
        host: String::new(),
        message_request: Some(MessageRequest::FileContainingSymbol(
            "app.v1.Orders".to_owned(),
        )),
    };
    let mut answers = ServerReflectionClient::new(channel)
        .server_reflection_info(tokio_stream::iter([request]))
        .await?
        .into_inner();
    let answer = answers.message().await?.ok_or("no reflection answer")?;
    match answer.message_response {
        Some(MessageResponse::FileDescriptorResponse(files)) => {
            log.push(format!("reflection {:?}", files.file_descriptor_proto));
        }
        other => return Err(format!("unexpected reflection answer: {other:?}").into()),
    }
    Ok(log)
}
