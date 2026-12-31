//! The extension cases again, with hosts from another crate. Those messages
//! have no field for an extension, so it stays among the unknown fields.
#![allow(warnings, clippy::all)]

include!(concat!(env!("OUT_DIR"), "/records/mod.rs"));

mod protos {
    pub use v4_parity::unittest_rust_proto;
    pub mod extensions_rust_proto {
        pub use crate::third_party_protobuf_rust_test::*;
        pub use v4_parity::parity::outside::TestExtensions;
        pub mod test_extensions {
            pub use crate::third_party_protobuf_rust_test::__EXTENSION_TestExtensions_NESTED_EXTENSION as NESTED_EXTENSION;
        }
    }
    pub mod parity_extensions_rust_proto {
        pub use crate::parity::ext::*;
        pub use v4_parity::parity::outside::Host;
    }
}

#[path = "../../native_cases/case_extensions.rs"]
mod case_extensions;

use googletest::prelude::*;
use protobuf::*;
use protos::parity_extensions_rust_proto::{self as local, Closed, Host, part};

#[gtest]
fn packed_and_expanded_records_mix() {
    // Tag 222: one value, a run of two, one value. Then the packed field 211.
    let wire = [0xf0, 0x0d, 1, 0xf2, 0x0d, 2, 2, 3, 0xf0, 0x0d, 4, 0x98, 0x0d, 1];
    let mut m = Host::parse(&wire).unwrap();
    assert_that!(local::EXPANDED.get(&m).iter().collect::<Vec<_>>(), eq(&vec![1, 2, 3, 4]));
    assert_that!(local::ZIGS.get(&m).iter().collect::<Vec<_>>(), eq(&vec![-1]));
    local::EXPANDED.get_mut(&mut m).set(0, 9);
    local::ZIGS.get_mut(&mut m).push(1);
    assert_that!(
        m.serialize().unwrap(),
        eq(&vec![0xf0, 0x0d, 9, 0xf0, 0x0d, 2, 0xf0, 0x0d, 3, 0xf0, 0x0d, 4, 0x9a, 0x0d, 2, 1, 2])
    );
}

#[gtest]
fn values_that_do_not_fit_stay_unknown() {
    // Closed enum 120 = 6 then 77, and repeated 220 = [5, 78].
    let wire = [0xc0, 0x07, 6, 0xc0, 0x07, 77, 0xe2, 0x0d, 2, 5, 78];
    let mut m = Host::parse(&wire).unwrap();
    assert_that!(local::CLOSED.get(&m), eq(Closed::Second));
    assert_that!(local::CLOSEDS.get(&m).iter().collect::<Vec<_>>(), eq(&vec![Closed::First]));
    local::CLOSED.set(&mut m, Closed::First);
    local::CLOSEDS.get_mut(&mut m).push(Closed::Second);
    let bytes = m.serialize().unwrap();
    assert_that!(bytes.windows(3).any(|w| w == [0xc0, 0x07, 77]), eq(true));
    assert_that!(bytes.windows(3).any(|w| w == [0xe0, 0x0d, 78]), eq(true));

    // A varint for the string, invalid UTF-8, and a truncated message.
    let wire = [0xb0, 0x07, 1, 0xb2, 0x07, 1, 0xff, 0xa2, 0x06, 2, 8, 0x80];
    let m = Host::parse(&wire).unwrap();
    assert_that!(local::LABEL.has(&m), eq(false));
    assert_that!(local::LABEL.get(&m), eq("none"));
    assert_that!(part::PART.get(&m).number(), eq(0));
    assert_that!(m.serialize().unwrap(), eq(&wire.to_vec()));
    let m = Host::parse(&[0xba, 0x07, 1, 0xff]).unwrap();
    assert_that!(local::LOOSE.get(&m).as_bytes(), eq(b"\xff".as_slice()));
}

