//! What safe code can do to a kernel through traits that anyone can implement.
use protobuf::prelude::*;
use protobuf::{IntoProxied, __internal::Private};
use v4_parity::unittest_rust_proto::TestAllTypes;

/// Says that it lends the bytes of a string, but is a number.
struct Liar;
impl IntoProxied<i32> for Liar {
    fn into_proxied(self, _: Private) -> i32 {
        7
    }
    fn borrowed_bytes(&self, _: Private) -> Option<&[u8]> {
        Some(b"the bytes of no number")
    }
}

#[test]
fn a_number_is_never_stored_as_a_string() {
    let mut m = TestAllTypes::new();
    for _ in 0..40 {
        m.repeated_int32_mut().push(Liar);
    }
    m.repeated_int32_mut().extend([Liar, Liar]);
    assert_eq!(m.repeated_int32().iter().collect::<Vec<_>>(), [7; 42]);
}
