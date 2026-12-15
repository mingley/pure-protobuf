use crate::Result;
use serde_json::{Map, Value};
use std::{env, fs, net::SocketAddr, rc::Rc, time::Duration};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Unary,
    Stream,
}

pub struct Config {
    pub driver: String,
    pub addr: SocketAddr,
    pub ca: Option<Vec<u8>>,
    pub message: Rc<Vec<u8>>,
    pub conns: usize,
    pub depth: usize,
    pub kind: Kind,
    pub warmup: Duration,
    pub seconds: Duration,
    pub pid: Option<u32>,
    pub server_alloc: Option<String>,
    pub client_alloc: Option<String>,
    pub tags: Map<String, Value>,
}

fn duration(s: &str) -> Result<Duration> {
    let d = Duration::try_from_secs_f64(s.parse()?)?;
    if d.is_zero() || d > Duration::from_secs(3600) {
        return Err("expected a positive window up to one hour".into());
    }
    Ok(d)
}

impl Config {
    #[expect(
        clippy::disallowed_methods,
        reason = "read local fixtures at startup before spawning any tasks"
    )]
    pub fn parse() -> Result<Self> {
        let mut cfg = Self {
            driver: "pbrs".into(),
            addr: "127.0.0.1:50051".parse()?,
            ca: None,
            message: Rc::default(),
            conns: 1,
            depth: 1,
            kind: Kind::Unary,
            warmup: Duration::from_secs(2),
            seconds: Duration::from_secs(5),
            pid: None,
            server_alloc: None,
            client_alloc: env::var("BENCH_ALLOC_FILE").ok(),
            tags: Map::new(),
        };
        let mut args = env::args().skip(1);
        while let Some(key) = args.next() {
            let value = args.next().ok_or("option needs a value")?;
            match key.as_str() {
                "--driver" if matches!(value.as_str(), "pbrs" | "tonic") => cfg.driver = value,
                "--addr" => cfg.addr = value.parse()?,
                "--tls-ca" => cfg.ca = Some(fs::read(value)?),
                "--msg" => cfg.message = Rc::new(fs::read(value)?),
                "--threads" if value == "1" => {}
                "--conns" => cfg.conns = value.parse()?,
                "--depth" => cfg.depth = value.parse()?,
                "--kind" if value == "unary" => cfg.kind = Kind::Unary,
                "--kind" if value == "stream" => cfg.kind = Kind::Stream,
                "--warmup" => cfg.warmup = duration(&value)?,
                "--seconds" => cfg.seconds = duration(&value)?,
                "--server-pid" => cfg.pid = Some(value.parse()?),
                "--alloc-file" => cfg.server_alloc = Some(value),
                "--tag" => {
                    let (key, val) = value.split_once('=').ok_or("expected tag=value")?;
                    if cfg.tags.insert(key.into(), val.into()).is_some() {
                        return Err("duplicate tag".into());
                    }
                }
                _ => return Err(format!("unsupported {key} {value} (one client thread)").into()),
            }
        }
        if !cfg.addr.ip().is_loopback()
            || cfg.message.is_empty()
            || !matches!(cfg.conns.checked_mul(cfg.depth), Some(1..=4096))
        {
            return Err("expected a loopback address, nonempty --msg and 1..4096 slots".into());
        }
        if cfg.client_alloc.is_some() && cfg.client_alloc == cfg.server_alloc {
            return Err("use independent client and server counters".into());
        }
        let transport = if cfg.ca.is_some() { "tls" } else { "h2c" };
        let kind = if cfg.kind == Kind::Unary {
            "unary"
        } else {
            "stream"
        };
        for (key, val) in [
            ("client", cfg.driver.as_str()),
            ("kind", kind),
            ("transport", transport),
        ] {
            if cfg.tags.get(key).is_some_and(|v| v != val) {
                return Err(format!("mismatched {key} tag").into());
            }
            cfg.tags.insert(key.into(), val.into());
        }
        Ok(cfg)
    }
}
