use googletest::prelude::*;
use protobuf::prelude::*;
use protobuf::*;
use unittest_rust_proto::*;

/// Generic over any message, with nothing beyond Google's own bounds.
fn edit<M: Message>(m: &mut M, other: &M) -> M {
    m.copy_from(other.as_view());
    let mut taken = M::default();
    taken.take_from(m.as_mut());
    taken
}

fn owned<T: Singular>(values: RepeatedView<'_, T>) -> Repeated<T> {
    let mut out = Repeated::<T>::new();
    values.into_proxied_into(&mut out);
    out
}

trait IntoExt<T: Singular> {
    fn into_proxied_into(self, out: &mut Repeated<T>);
}
impl<T: Singular> IntoExt<T> for RepeatedView<'_, T> {
    fn into_proxied_into(self, out: &mut Repeated<T>) {
        AsMut::as_mut(out).copy_from(self);
    }
}

#[gtest]
fn generic_messages_copy_and_take() {
    let mut a = TestAllTypes::new();
    let mut b = TestAllTypes::new();
    b.set_optional_int32(7);
    let c = edit(&mut a, &b);
    assert_that!(c.optional_int32(), eq(7));
    assert_that!(a.has_optional_int32(), eq(false));
}

#[gtest]
fn generic_repeated_copy() {
    let mut m = TestAllTypes::new();
    m.set_repeated_string(["a", "b"].into_iter());
    m.set_repeated_int32([1, 2, 3].into_iter());
    assert_that!(owned(m.repeated_string()).as_view().len(), eq(2));
    let ints = owned(m.repeated_int32());
    assert_that!(ints.as_view().iter().rev().collect::<Vec<_>>(), eq(&vec![3, 2, 1]));
    assert_that!(ints.as_view().first(), some(eq(1)));
    assert_that!(ints.as_view().last(), some(eq(3)));
}

#[gtest]
fn string_search() {
    let mut m = TestAllTypes::new();
    m.set_optional_string("  hello world ");
    let s: &ProtoStr = m.optional_string();
    assert_that!(s.contains("lo w"), eq(true));
    assert_that!(s.find("world"), some(eq(8)));
    assert_that!(s.trim_ascii(), eq(ProtoStr::from_str("hello world")));
    assert_that!(s.starts_with(" "), eq(true));
    assert_that!(s.ends_with(b"d "), eq(true));
    assert!(s < "zzz");
    assert!("  hello world " == s);
    assert_that!(format!("{:?}", ProtoStr::from_utf8_unchecked(b"a\xff\"")), eq("\"a\\xFF\\\"\""));
    let text: std::result::Result<&str, _> = s.try_into();
    assert_that!(text.is_ok(), eq(true));
}

#[gtest]
fn oneof_setters_clear_the_other_members() {
    let mut m = TestAllTypes::new();
    m.set_oneof_uint32(3);
    m.set_oneof_bytes(b"x");
    assert_that!(m.has_oneof_uint32(), eq(false));
    // Google 4.36.2 keeps the old case when `_mut()` replaces another member,
    // so only `tests/typed.rs` covers that call.
    m.clear_oneof_bytes();
    m.oneof_nested_message_mut().set_bb(4);
    assert_that!(m.has_oneof_bytes(), eq(false));
    assert_that!(m.oneof_nested_message().bb(), eq(4));
    m.set_oneof_string("s");
    assert_that!(m.has_oneof_nested_message(), eq(false));
}

#[gtest]
fn oneof_enums_report_the_member_that_is_set() {
    use test_all_types::{OneofFieldCase, OneofFieldOneof};
    let mut m = TestAllTypes::new();
    assert_that!(m.oneof_field_case(), eq(OneofFieldCase::not_set));
    assert!(matches!(m.oneof_field(), OneofFieldOneof::not_set(_)));
    m.set_oneof_string("s");
    assert_that!(m.as_view().oneof_field_case(), eq(OneofFieldCase::OneofString));
    assert!(matches!(m.as_view().oneof_field(), OneofFieldOneof::OneofString(s) if s == "s"));
    m.clear_oneof_string();
    m.oneof_nested_message_mut().set_bb(4);
    assert!(matches!(m.oneof_field(), OneofFieldOneof::OneofNestedMessage(v) if v.bb() == 4));
}

/// Views hand out data that outlives the view itself.
fn name<'a>(view: TestAllTypesView<'a>) -> &'a ProtoStr {
    view.optional_string()
}
fn child<'a>(view: TestAllTypesView<'a>) -> i32 {
    let nested: test_all_types::NestedMessageView<'a> = view.optional_nested_message();
    nested.bb()
}

#[gtest]
fn views_keep_the_message_lifetime() {
    let mut m = TestAllTypes::new();
    m.set_optional_string("n");
    m.optional_nested_message_mut().set_bb(9);
    assert_that!(name(m.as_view()), eq("n"));
    assert_that!(child(m.as_view()), eq(9));
}
