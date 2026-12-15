//! One real generated client per connection, cloned only within its depth group.
use crate::{Config, Kind, Result, Slot};
use pbrs::{Parse, Serialize};
use pbrs_grpc::{Channel, ChannelConfig, ClientTls, Request};
use prost::Message;
use std::rc::Rc;
use std::time::Instant;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::{Certificate, ClientTlsConfig, Endpoint};

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!(concat!(env!("OUT_DIR"), "/bench.rs"));
}
#[allow(dead_code, unused, nonstandard_style, clippy::all)]
pub(crate) mod peer {
    include!(concat!(env!("OUT_DIR"), "/tonic/bench.rs"));
}

type Tonic = peer::bench_client::BenchClient<tonic::transport::Channel>;
const STREAM: u32 = 1 << 20;
const CONNECTION: u32 = 16 << 20;

#[derive(Clone)]
pub enum Client {
    Native(native::BenchClient, Rc<native::Small>),
    Tonic(Tonic, Rc<peer::Small>),
}

impl Client {
    pub async fn connect(cfg: &Config) -> Result<Self> {
        let authority = format!("localhost:{}", cfg.addr.port());
        let ca = cfg.ca.as_deref();
        if cfg.driver == "pbrs" {
            let input = native::Small::parse(&cfg.message)?;
            if input.serialize()? != *cfg.message {
                return Err("expected canonical bench.Small".into());
            }
            let config = ChannelConfig::default()
                .initial_stream_window_size(STREAM)
                .initial_connection_window_size(CONNECTION);
            let channel = match ca {
                Some(pem) => {
                    Channel::connect_tls_with(cfg.addr, config, ClientTls::ca("localhost", pem)?)
                        .await?
                }
                None => Channel::connect_with(cfg.addr, config).await?,
            };
            let channel = channel.origin(authority.as_str())?;
            Ok(Self::Native(
                native::BenchClient::new(channel),
                Rc::new(input),
            ))
        } else {
            let input = peer::Small::decode(cfg.message.as_slice())?;
            if input.encode_to_vec() != *cfg.message {
                return Err("expected canonical bench.Small".into());
            }
            let scheme = if ca.is_some() { "https" } else { "http" };
            let mut endpoint = Endpoint::from_shared(format!("{scheme}://{}", cfg.addr))?
                .origin(format!("{scheme}://{authority}").parse()?)
                .initial_stream_window_size(STREAM)
                .initial_connection_window_size(CONNECTION);
            if let Some(pem) = ca {
                endpoint = endpoint.tls_config(
                    ClientTlsConfig::new()
                        .domain_name("localhost")
                        .ca_certificate(Certificate::from_pem(pem)),
                )?;
            }
            Ok(Self::Tonic(
                Tonic::new(endpoint.connect().await?),
                Rc::new(input),
            ))
        }
    }

    pub async fn drive(self, kind: Kind, mut slot: Slot) -> Result<()> {
        match (self, kind) {
            (Self::Native(client, input), Kind::Unary) => {
                while slot.active() {
                    let start = Instant::now();
                    let reply = client
                        .unary(Request::new((*input).clone()))
                        .await?
                        .into_inner();
                    reply.encode(&mut slot.output)?;
                    slot.record(start)?;
                }
            }
            (Self::Tonic(mut client, input), Kind::Unary) => {
                while slot.active() {
                    let start = Instant::now();
                    let reply = client.unary((*input).clone()).await?.into_inner();
                    reply.encode(&mut slot.output)?;
                    slot.record(start)?;
                }
            }
            (Self::Native(client, input), Kind::Stream) => {
                let mut start = Instant::now();
                let (tx, call) = client.stream(Request::new(()));
                // Some servers wait for data before returning response headers.
                tx.send((*input).clone()).await?;
                let mut rx = call.await?.into_inner();
                loop {
                    let reply = rx.message().await?.ok_or("missing response")?;
                    reply.encode(&mut slot.output)?;
                    slot.record(start)?;
                    if !slot.active() {
                        break;
                    }
                    start = Instant::now();
                    tx.send((*input).clone()).await?;
                }
                tx.close();
                if rx.message().await?.is_some() {
                    return Err("extra response on stream".into());
                }
            }
            (Self::Tonic(mut client, input), Kind::Stream) => {
                let mut start = Instant::now();
                let (tx, requests) = tokio::sync::mpsc::channel(1);
                tx.send((*input).clone()).await?;
                let mut rx = client
                    .stream(ReceiverStream::new(requests))
                    .await?
                    .into_inner();
                loop {
                    let reply = rx.message().await?.ok_or("missing response")?;
                    reply.encode(&mut slot.output)?;
                    slot.record(start)?;
                    if !slot.active() {
                        break;
                    }
                    start = Instant::now();
                    tx.send((*input).clone()).await?;
                }
                drop(tx);
                if rx.message().await?.is_some() {
                    return Err("extra response on stream".into());
                }
            }
        }
        if !slot.measured {
            return Err("slot completed no measured exchanges".into());
        }
        Ok(())
    }
}
