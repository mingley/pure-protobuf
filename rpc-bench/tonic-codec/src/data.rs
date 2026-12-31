//! Field values that every codec builds from and sums the same way.

pub const NAMES: [&str; 8] = [
    "Ada",
    "Grace Hopper",
    "Linus",
    "Margaret Hamilton",
    "Ken",
    "Barbara Liskov",
    "Dennis",
    "Radia",
];
pub const EMAILS: [&str; 4] = [
    "ada@example.com",
    "grace.hopper@navy.example.org",
    "margaret.hamilton@apollo.example.net",
    "radia@bridge.example",
];
pub const CITIES: [&str; 4] = ["London", "New York", "São Paulo", "Copenhagen"];
pub const TAGS: [&str; 6] = [
    "gift",
    "express",
    "eu-west",
    "fragile",
    "repeat-customer",
    "beta",
];
pub const LABELS: [(&str, &str); 4] = [
    ("channel", "mobile"),
    ("warehouse", "ams-04"),
    ("campaign", "winter-2026"),
    ("experiment", "checkout-b"),
];
pub const ORDER_ID: &str = "ord_01JH8Z6Q4M7T2X9K3N5P";
pub const TRACE_ID: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
pub const USER_ID: &str = "usr_7f3a9c2e51";
pub const REGION: &str = "eu-west-1";
pub const NEXT_PAGE: &str = "eyJvZmZzZXQiOjIwMCwic29ydCI6Im5hbWUifQ";
pub const FILTER: &str = "active = true AND score > 10";
pub const TOPIC: &str = "orders/eu-west-1";
pub const KINDS: [&str; 3] = ["created", "updated", "shipped"];
pub const BODIES: [&str; 2] = [
    "order ord_01JH8Z6Q4M7T2X9K3N5P moved to packing",
    "carrier picked up parcel 2 of 3 at 14:02",
];
pub const T0: i64 = 1_767_139_200_000_000;

pub fn pick<T: Copy>(from: &[T], n: u64) -> T {
    from[n as usize % from.len()]
}

/// One- to three-byte values, as counters and small measurements are.
pub fn sample(n: u64, i: usize) -> i32 {
    let x = (n.wrapping_add(i as u64)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((x >> 40) & (0x7f << ((x >> 60) & 0xf).min(12))) as i32
}

/// Use a string without hashing all of it.
#[inline]
pub fn touch(s: &[u8]) -> u64 {
    match s {
        [first, .., last] => s.len() as u64 + u64::from(*first) + u64::from(*last),
        [only] => 1 + u64::from(*only),
        [] => 0,
    }
}
