//! Build and read the pbrs messages. Mirrors `prost_messages` line by line.
use crate::data::*;

pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/pbrs/shapes.rs"));
}
use pb::*;

pub fn tiny_request(n: u64) -> TinyRequest {
    let mut m = TinyRequest::new();
    m.set_id(n);
    m.set_name(pick(&NAMES, n));
    m
}
pub fn tiny_reply(r: &TinyRequest, _: usize) -> TinyReply {
    let mut m = TinyReply::new();
    m.set_id(r.id() + 1);
    m.set_name(r.name());
    m
}
pub fn read_tiny(r: &TinyReply) -> u64 {
    r.id() + touch(r.name().as_bytes())
}

fn order(n: u64, id: &pbrs::ProtoStr, customer: &pbrs::ProtoStr) -> Order {
    let mut actor = Actor::new();
    actor.set_user_id(USER_ID);
    actor.set_email(pick(&EMAILS, n));
    actor.set_verified(true);
    let mut meta = Meta::new();
    meta.set_trace_id(TRACE_ID);
    meta.set_region(REGION);
    meta.set_created_at_us(T0 + n as i64);
    meta.set_actor(actor);
    let mut m = Order::new();
    m.set_order_id(id);
    m.set_customer(customer);
    for i in 0..4 {
        m.tags_mut().push(pick(&TAGS, n + i));
    }
    for (k, v) in LABELS {
        m.labels_mut().insert(k, v);
    }
    m.set_meta(meta);
    m.set_priority(Priority::High);
    m.set_amount(129.95);
    m.set_quantity(3);
    m
}
pub fn order_request(n: u64) -> Order {
    order(n, ORDER_ID.into(), pick(&NAMES, n).into())
}
pub fn read_order(o: &Order) -> u64 {
    let mut sum = touch(o.order_id().as_bytes()) + touch(o.customer().as_bytes());
    for tag in o.tags() {
        sum += touch(tag.as_bytes());
    }
    for (k, v) in o.labels() {
        sum += touch(k.as_bytes()) + touch(v.as_bytes());
    }
    if let Some(m) = o.meta_opt() {
        sum += touch(m.trace_id().as_bytes())
            + touch(m.region().as_bytes())
            + m.created_at_us() as u64;
        if let Some(a) = m.actor_opt() {
            sum += touch(a.user_id().as_bytes())
                + touch(a.email().as_bytes())
                + u64::from(a.verified());
        }
    }
    sum + i32::from(o.priority()) as u64 + o.amount() as u64 + u64::from(o.quantity())
}
pub fn order_reply(o: &Order, _: usize) -> Order {
    order(read_order(o), o.order_id(), o.customer())
}

pub fn list_request(n: u64) -> ListRequest {
    let mut m = ListRequest::new();
    m.set_page(n as u32 % 100);
    m.set_page_size(100);
    m.set_filter(FILTER);
    m
}
pub fn list_reply(r: &ListRequest, _: usize) -> ListReply {
    let base = u64::from(r.page()) * 100 + touch(r.filter().as_bytes());
    let mut m = ListReply::new();
    m.set_records((base..base + u64::from(r.page_size())).map(|i| {
        let mut record = Record::new();
        record.set_id(1_000_000 + i);
        record.set_name(pick(&NAMES, i));
        record.set_email(pick(&EMAILS, i));
        record.set_city(pick(&CITIES, i));
        record.set_score(i as f64 * 0.5);
        record.set_updated_at_us(T0 + i as i64);
        record.set_active(true);
        record.set_visits((i * 7) as u32);
        record
    }));
    m.set_next_page(NEXT_PAGE);
    m
}
pub fn read_list(r: &ListReply) -> u64 {
    let mut sum = touch(r.next_page().as_bytes());
    for r in r.records() {
        sum += r.id()
            + touch(r.name().as_bytes())
            + touch(r.email().as_bytes())
            + touch(r.city().as_bytes())
            + r.score() as u64
            + r.updated_at_us() as u64
            + u64::from(r.active())
            + u64::from(r.visits());
    }
    sum
}

pub fn packed_request(n: u64) -> Samples {
    let mut m = Samples::new();
    m.set_values((0..1024).map(|i| sample(n, i)));
    m
}
pub fn packed_reply(r: &Samples, _: usize) -> Totals {
    let mut total = 0;
    let mut m = Totals::new();
    m.set_values(r.values().iter().map(|v| {
        total += i64::from(v);
        total
    }));
    m
}
pub fn read_packed(r: &Totals) -> u64 {
    r.values().iter().map(|v| v as u64).sum()
}

pub fn stream_request(n: u64) -> Subscribe {
    let mut m = Subscribe::new();
    m.set_id(n);
    m.set_topic(TOPIC);
    m
}
pub fn stream_reply(r: &Subscribe, i: usize) -> Event {
    let n = r.id() + i as u64 + touch(r.topic().as_bytes());
    let mut m = Event::new();
    m.set_sequence(n);
    m.set_at_us(T0 + n as i64);
    m.set_kind(pick(&KINDS, n));
    m.set_body(pick(&BODIES, n));
    m
}
pub fn read_event(e: &Event) -> u64 {
    e.sequence() + e.at_us() as u64 + touch(e.kind().as_bytes()) + touch(e.body().as_bytes())
}
