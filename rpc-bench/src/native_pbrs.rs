//! Matched TestService for the opt-in pbrs noise fixture. Keep the general
//! interop service and its metadata, status and compression tests independent.

use crate::{REPLY_QUEUE_DEPTH, payload};
use pbrs_grpc::{
    Payload, Request, Response, Server, SimpleRequest, SimpleResponse, Status, StreamSender,
    Streaming, StreamingInputCallRequest, StreamingInputCallResponse, StreamingOutputCallRequest,
    StreamingOutputCallResponse, TestService, TestServiceServer,
};

pub fn router() -> pbrs_grpc::Router {
    Server::new(TestServiceServer::new(Noise)).into_router()
}

struct Noise;

fn response(size: i32) -> Result<Payload, Status> {
    let mut out = Payload::new();
    out.set_body(payload::response_body(size.max(0) as usize).map_err(Status::invalid_argument)?);
    Ok(out)
}

fn plan(req: StreamingOutputCallRequest) -> Result<Vec<i32>, Status> {
    payload::validate_request(req.payload().body()).map_err(Status::invalid_argument)?;
    Ok(req.response_parameters().iter().map(|p| p.size()).collect())
}

async fn emit(
    tx: &StreamSender<StreamingOutputCallResponse>,
    sizes: Vec<i32>,
) -> Result<bool, Status> {
    for size in sizes {
        let mut msg = StreamingOutputCallResponse::new();
        msg.set_payload(response(size)?);
        if tx.send(msg).await.is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}

impl TestService for Noise {
    async fn unary_call(
        &self,
        req: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let req = req.into_inner();
        payload::validate_request(req.payload().body()).map_err(Status::invalid_argument)?;
        let mut out = SimpleResponse::new();
        out.set_payload(response(req.response_size())?);
        Ok(Response::new(out))
    }

    async fn streaming_input_call(
        &self,
        req: Request<Streaming<StreamingInputCallRequest>>,
    ) -> Result<Response<StreamingInputCallResponse>, Status> {
        let mut stream = req.into_inner();
        let mut total = 0;
        while let Some(item) = stream.message().await? {
            total = payload::add_upload(total, item.payload().body())
                .map_err(Status::invalid_argument)?;
        }
        let mut out = StreamingInputCallResponse::new();
        out.set_aggregated_payload_size(total);
        Ok(Response::new(out))
    }

    async fn streaming_output_call(
        &self,
        req: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let sizes = plan(req.into_inner())?;
        let (tx, stream) = Streaming::channel(REPLY_QUEUE_DEPTH);
        tokio::spawn(async move {
            if let Err(status) = emit(&tx, sizes).await {
                tx.fail(status).await;
            }
        });
        Ok(Response::new(stream))
    }

    async fn full_duplex_call(
        &self,
        req: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let mut inbound = req.into_inner();
        let (tx, stream) = Streaming::channel(REPLY_QUEUE_DEPTH);
        tokio::spawn(async move {
            let result = async {
                while let Some(req) = inbound.message().await? {
                    if !emit(&tx, plan(req)?).await? {
                        break;
                    }
                }
                Ok::<_, Status>(())
            }
            .await;
            if let Err(status) = result {
                tx.fail(status).await;
            }
        });
        Ok(Response::new(stream))
    }
}
