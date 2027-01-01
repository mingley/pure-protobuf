//! Which overlong numbers a decoder accepts, and what it reads from them.

use googletest::prelude::*;
use protobuf::prelude::*;
use protobuf::*;
use crate::target::canonical;
use parity_rust_proto::*;
use unittest_proto3_rust_proto::TestAllTypes;

/// Nine set groups, then a tenth byte. Only its lowest bit fits in 64 bits.
fn ten_bytes(last: u8) -> Vec<u8> {
    [&[0xff; 9][..], &[last]].concat()
}

#[gtest]
fn bits_above_64_are_dropped() {
    for last in 0..0x80 {
        let value = (u64::MAX >> 1) | (u64::from(last) << 63);
        let number = ten_bytes(last);

        let m = TestAllTypes::parse(&[&[0x20][..], &number].concat()).unwrap();
        assert_that!(m.optional_uint64(), eq(value));
        let m = TestAllTypes::parse(&[&[0x08][..], &number].concat()).unwrap();
        assert_that!(m.optional_int32(), eq(-1));

        let run = [&[1, 2][..], &number, &[3]].concat();
        let m = OtherView::parse(&[&[0x0a, run.len() as u8][..], &run].concat()).unwrap();
        assert_that!(m.all().iter().collect::<Vec<_>>(), eq(&vec![1, 2, value, 3]));
        let mut built = OtherView::new();
        built.set_all([1, 2, value, 3].into_iter());
        assert_that!(canonical(&m), eq(&built.serialize().unwrap()));
    }
}

#[gtest]
fn an_eleventh_byte_is_an_error() {
    for last in [0x80, 0xff] {
        let number = [&ten_bytes(last)[..], &[0]].concat();
        assert!(TestAllTypes::parse(&[&[0x20][..], &number].concat()).is_err());
        assert!(OtherView::parse(&[&[0x0a, 11][..], &number].concat()).is_err());
    }
}

#[gtest]
fn lengths_and_tags_take_at_most_five_bytes() {
    let padded = |first: u8, zeros: usize| [&[first][..], &vec![0x80; zeros], &[0]].concat();
    for zeros in 0..9 {
        let valid = zeros + 2 <= 5;
        let length = [&[0x0a][..], &padded(0x82, zeros), &[1, 2]].concat();
        assert_that!(OtherView::parse(&length).is_ok(), eq(valid));
        let tag = [&padded(0x88, zeros)[..], &[1]].concat();
        assert_that!(OtherView::parse(&tag).is_ok(), eq(valid));
    }
}
