//! Build and read the Prost messages.
use crate::data::*;

pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/prost/shapes.rs"));
}
use pb::*;

pub fn tiny_request(n: u64) -> TinyRequest {
    TinyRequest {
        id: n,
        name: pick(&NAMES, n).into(),
    }
}
pub fn tiny_reply(r: &TinyRequest, _: usize) -> TinyReply {
    TinyReply {
        id: r.id + 1,
        name: r.name.as_str().into(),
    }
}
pub fn read_tiny(r: &TinyReply) -> u64 {
    r.id + touch(r.name.as_bytes())
}

fn order(n: u64, id: &str, customer: &str) -> Order {
    Order {
        order_id: id.into(),
        customer: customer.into(),
        tags: (0..4).map(|i| pick(&TAGS, n + i).into()).collect(),
        labels: LABELS
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
        meta: Some(Meta {
            trace_id: TRACE_ID.into(),
            region: REGION.into(),
            created_at_us: T0 + n as i64,
            actor: Some(Actor {
                user_id: USER_ID.into(),
                email: pick(&EMAILS, n).into(),
                verified: true,
            }),
        }),
        priority: Priority::High.into(),
        amount: 129.95,
        quantity: 3,
    }
}
pub fn order_request(n: u64) -> Order {
    order(n, ORDER_ID, pick(&NAMES, n))
}
pub fn read_order(o: &Order) -> u64 {
    let mut sum = touch(o.order_id.as_bytes()) + touch(o.customer.as_bytes());
    for tag in &o.tags {
        sum += touch(tag.as_bytes());
    }
    for (k, v) in &o.labels {
        sum += touch(k.as_bytes()) + touch(v.as_bytes());
    }
    if let Some(m) = &o.meta {
        sum += touch(m.trace_id.as_bytes()) + touch(m.region.as_bytes()) + m.created_at_us as u64;
        if let Some(a) = &m.actor {
            sum += touch(a.user_id.as_bytes()) + touch(a.email.as_bytes()) + u64::from(a.verified);
        }
    }
    sum + o.priority as u64 + o.amount as u64 + u64::from(o.quantity)
}
pub fn order_reply(o: &Order, _: usize) -> Order {
    order(read_order(o), &o.order_id, &o.customer)
}

pub fn list_request(n: u64) -> ListRequest {
    ListRequest {
        page: n as u32 % 100,
        page_size: 100,
        filter: FILTER.into(),
    }
}
pub fn list_reply(r: &ListRequest, _: usize) -> ListReply {
    let base = u64::from(r.page) * 100 + touch(r.filter.as_bytes());
    ListReply {
        records: (base..base + u64::from(r.page_size))
            .map(|i| Record {
                id: 1_000_000 + i,
                name: pick(&NAMES, i).into(),
                email: pick(&EMAILS, i).into(),
                city: pick(&CITIES, i).into(),
                score: i as f64 * 0.5,
                updated_at_us: T0 + i as i64,
                active: true,
                visits: (i * 7) as u32,
            })
            .collect(),
        next_page: NEXT_PAGE.into(),
    }
}
pub fn read_list(r: &ListReply) -> u64 {
    let mut sum = touch(r.next_page.as_bytes());
    for r in &r.records {
        sum += r.id
            + touch(r.name.as_bytes())
            + touch(r.email.as_bytes())
            + touch(r.city.as_bytes())
            + r.score as u64
            + r.updated_at_us as u64
            + u64::from(r.active)
            + u64::from(r.visits);
    }
    sum
}

pub fn packed_request(n: u64) -> Samples {
    Samples {
        values: (0..1024).map(|i| sample(n, i)).collect(),
    }
}
pub fn packed_reply(r: &Samples, _: usize) -> Totals {
    let mut total = 0;
    Totals {
        values: r
            .values
            .iter()
            .map(|v| {
                total += i64::from(*v);
                total
            })
            .collect(),
    }
}
pub fn read_packed(r: &Totals) -> u64 {
    r.values.iter().map(|v| *v as u64).sum()
}

pub fn stream_request(n: u64) -> Subscribe {
    Subscribe {
        id: n,
        topic: TOPIC.into(),
    }
}
pub fn stream_reply(r: &Subscribe, i: usize) -> Event {
    let n = r.id + i as u64 + touch(r.topic.as_bytes());
    Event {
        sequence: n,
        at_us: T0 + n as i64,
        kind: pick(&KINDS, n).into(),
        body: pick(&BODIES, n).into(),
    }
}
pub fn read_event(e: &Event) -> u64 {
    e.sequence + e.at_us as u64 + touch(e.kind.as_bytes()) + touch(e.body.as_bytes())
}
