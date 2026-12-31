//! Exercise generated owners against the same schemas as the kernel comparison.
#![allow(clippy::unwrap_used, reason = "known-good test messages")]

#[allow(unused, nonstandard_style, clippy::all)]
mod batch {
    include!(env!("BATCH_RS"));
}

macro_rules! schema {
    ($name:ident, $file:literal) => {
        #[allow(unused, nonstandard_style, clippy::all)]
        mod $name {
            include!(concat!(env!("RECORDS"), "/", $file, "/generated.rs"));
        }
    };
}
schema!(grpc, "src/proto/grpc/testing");
schema!(gm12, "message1_proto2/benchmarks");
schema!(gm13, "message1_proto3/benchmarks");
schema!(gm2, "message2/benchmarks");

use batch::Batch;
use grpc::{Payload, SimpleRequest};
use protobuf::__internal::{Private, runtime::UpbGetMessagePtr};
use protobuf::{
    Clear, ClearAndParse, CopyFrom, IntoView, Parse, ProtoBytes, Repeated, Serialize, TakeFrom,
};
/// The kernel with fixed offsets builds the tree at once and writes a message
/// that did not change as it came. Input that fails to merge changes nothing.
const FIXED: bool = cfg!(feature = "fixed-kernel");

/// Whether the message still has its input.
fn pending<T: UpbGetMessagePtr>(v: &T) -> bool {
    v.canonical_wire(Private).is_some()
}
/// Building the tree on demand gives up the input. The other kernel has both.
fn built<T: UpbGetMessagePtr>(v: &T) -> bool {
    pending(v) == FIXED
}
/// The same as `exact` for a message whose input was not in canonical form.
fn normal<T: protobuf::Message>(v: &T, bytes: &[u8]) {
    if FIXED {
        exact(&changed(v), bytes);
    } else {
        exact(v, bytes);
    }
}
/// The same content, not taken from input.
fn changed<T: protobuf::Message>(v: &T) -> T {
    let mut copy = T::default();
    copy.merge_from(v.as_view());
    copy
}
fn field(tag: u8, bytes: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    let mut n = bytes.len();
    while n >= 128 {
        v.push(n as u8 | 128);
        n >>= 7;
    }
    v.push(n as u8);
    v.extend_from_slice(bytes);
    v
}
fn exact<T: Serialize>(v: &T, bytes: &[u8]) {
    assert_eq!(v.serialized_len(), bytes.len());
    assert_eq!(v.serialize().unwrap(), bytes);
    let mut out = vec![1];
    v.encode(&mut out).unwrap();
    assert_eq!(&out[1..], bytes);
}
#[test]
fn fixed_views_survive_materialization() {
    for n in [0, 1, 4, 128] {
        for width in [0, 1, 8, 31, 126, 127, 128, 255, 4096] {
            let item = vec![65u8; width];
            let wire = field(10, &item).repeat(n);
            let mut input = wire.clone();
            let msg = Batch::parse(&input).unwrap();
            input.fill(0);
            assert!(pending(&msg));
            exact(&msg, &wire);
            let values = msg.values();
            assert_eq!(values.len(), n);
            assert_eq!(values.get(usize::MAX), None);
            if n > 0 {
                assert_eq!(values.get(n - 1), Some(item.as_slice()));
            }
            assert_eq!(values.get(n), None);
            assert!(msg.single().is_empty() && msg.labels().is_empty());
            let mut items = values.iter();
            let at = n / 2;
            if n > 0 {
                assert_eq!(items.nth(at), Some(item.as_slice()));
            }
            assert_eq!(items.len(), n.saturating_sub(at + 1));
            assert!(pending(&msg));
            let tree = msg.as_view();
            let _ = tree.get_ptr(Private);
            assert!(built(&msg));
            assert!(items.all(|value| value == item));
            assert!(values.iter().eq(tree.values()));
            exact(&msg, &wire);
        }
    }
}

#[test]
fn repeated_getters_distinguish_absent_fields_from_mixed_frames() {
    for wire in [b"".as_slice(), b"\x08\x01"] {
        let stats = grpc::LoadBalancerStatsRequest::parse(wire).unwrap();
        assert!(stats.metadata_keys().is_empty());
        assert!(pending(&stats));
    }
    let wire = b"\x08\x01\x1a\x03abc\x1a\x00\x1a\x03xyz";
    let stats = grpc::LoadBalancerStatsRequest::parse(wire).unwrap();
    assert!(pending(&stats));
    let mut keys = stats.metadata_keys().iter();
    assert_eq!(keys.next().unwrap().as_bytes(), b"abc");
    assert_eq!(keys.nth(1).unwrap().as_bytes(), b"xyz");
    assert_eq!(keys.len(), 0);
    exact(&stats, wire);
}

#[test]
fn merging_after_verified_runs_still_checks_text_and_retains_the_valid_prefix() {
    // The first two frames straddle the inline capacity. Both have a
    // scalar followed by a contiguous run of repeated UTF-8 fields.
    for n in [20, 21, 128, 4096] {
        let keys = [field(26, &vec![b'x'; n]), field(26, b"")].concat();
        let wire = [&[8, 1][..], &keys].concat();
        let mut request = grpc::LoadBalancerStatsRequest::parse(&wire).unwrap();
        assert!(pending(&request));
        assert_eq!(request.metadata_keys().len(), 2);
        assert!(built(&request));
        exact(&request, &wire);

        let extra = field(26, "λ".as_bytes());
        let edit = [&extra[..], &[8, 2, 26, 1, 0xff]].concat();
        assert!(request.merge_from_bytes(&edit).is_err());
        let prefix = [&[8, 2][..], &keys, &extra].concat();
        exact(&request, if FIXED { &wire } else { &prefix });
    }
}

#[test]
fn fixed_width_iterators_skip_by_record_and_stay_exhausted() {
    for width in [0, 1, 8, 127, 128, 16383] {
        let wire: Vec<_> = (1..=5).flat_map(|n| field(10, &vec![n; width])).collect();
        let msg = Batch::parse(&wire).unwrap();
        let mut values = msg.values().iter();
        assert_eq!(values.nth(1).unwrap(), vec![2; width]);
        assert_eq!(values.next().unwrap(), vec![3; width]);
        assert_eq!(values.len(), 2);
        assert!(values.nth(usize::MAX).is_none());
        assert_eq!(values.len(), 0);
        assert!(values.next().is_none());
        assert!(pending(&msg));
    }
}

#[test]
fn utf8_cursors_cross_materialization_and_the_length_boundary() {
    for width in [0, 1, 8, 127, 128] {
        let labels: Vec<_> = (b'a'..=b'e')
            .map(|byte| {
                let mut value = vec![byte; width];
                if width >= 2 {
                    value[..2].copy_from_slice("λ".as_bytes());
                }
                value
            })
            .collect();
        let wire: Vec<_> = labels.iter().flat_map(|value| field(18, value)).collect();
        let msg = Batch::parse(&wire).unwrap();
        let mut cursor = msg.labels().iter();
        assert_eq!(cursor.next().unwrap().as_bytes(), labels[0]);
        assert_eq!(cursor.nth(1).unwrap().as_bytes(), labels[2]);
        assert_eq!(cursor.len(), 2);
        assert!(pending(&msg));
        let _ = msg.as_view().get_ptr(Private);
        assert!(built(&msg));
        assert_eq!(cursor.last().unwrap().as_bytes(), labels[4]);
        assert!(msg.labels().iter().map(|v| v.as_bytes()).eq(&labels));
        let mut exhausted = msg.labels().iter();
        assert!(exhausted.nth(usize::MAX).is_none());
        assert_eq!(exhausted.size_hint(), (0, Some(0)));
        assert!(exhausted.next().is_none());
        exact(&msg, &wire);
    }
}

#[test]
fn setters_copy_borrowed_views_before_owners_change() {
    for n in [1, 4, 8, 64] {
        let bytes = field(10, b"abcd").repeat(n);
        let text = field(18, "λ".as_bytes()).repeat(n);
        let mut combined = bytes.clone();
        combined.extend(&text);
        let mut a = Batch::parse(&bytes).unwrap();
        let mut b = Batch::parse(&text).unwrap();
        let mut dest = Batch::new();
        dest.set_values(a.values());
        dest.set_labels(b.labels());
        exact(&dest, &combined);
        assert!(pending(&a) && pending(&b));
        let mut plain = Repeated::<ProtoBytes>::new();
        plain.as_mut().copy_from(a.values());
        assert_eq!(plain.len(), n);
        let mut copied = Batch::new();
        copied.values_mut().copy_from(a.values());
        copied.labels_mut().copy_from(b.labels());
        exact(&copied, &combined);
        a.values_mut().set(n - 1, b"tail".as_slice());
        b.labels_mut().set(0, "updated");
        assert_eq!(a.values().get(n - 1), Some(b"tail".as_slice()));
        assert_eq!(b.labels().get(0).unwrap().as_bytes(), b"updated");
        assert!(!pending(&a) && !pending(&b));
        a.values_mut().push(b"more".as_slice());
        b.labels_mut().push("λ");
        assert_eq!(a.values_mut().into_view().len(), n + 1);
        assert_eq!(b.labels_mut().into_view().len(), n + 1);
        a.values_mut().clear();
        b.labels_mut().clear();
        exact(&a, &[]);
        exact(&b, &[]);
        drop((a, b));
        exact(&dest, &combined);
        exact(&copied, &combined);
        assert!(plain.as_view().iter().all(|x| x == b"abcd"));
    }
}

#[test]
fn replace_merge_and_move_keep_the_replacement_authoritative() {
    let original = field(10, b"start").repeat(8);
    let replacement = field(18, b"end").repeat(4);
    let mut msg = Batch::parse(&original).unwrap();
    let old = msg.clone();
    assert!(pending(&msg) && pending(&old));
    msg.clear_and_parse(&replacement).unwrap();
    exact(&msg, &replacement);
    assert!(msg.values().is_empty());
    let mut dest = Batch::parse(&original).unwrap();
    dest.take_from(msg.as_mut());
    exact(&msg, &[]);
    exact(&dest, &replacement);
    dest.copy_from(old.as_view());
    exact(&dest, &original);
    dest.clear();
    exact(&dest, &[]);
    dest.merge_from_bytes(&replacement).unwrap();
    exact(&dest, &replacement);
    let mut pending_merge = Batch::parse(&original).unwrap();
    pending_merge.merge_from_bytes(&replacement).unwrap();
    exact(
        &pending_merge,
        &[original.clone(), replacement.clone()].concat(),
    );
    exact(&old, &original);
    pending_merge.set_single(b"value".as_slice());
    assert_eq!(pending_merge.single(), b"value");
    let mut replaced = Batch::parse(&field(26, b"old")).unwrap();
    assert!(pending(&replaced));
    replaced.set_single(b"new".as_slice());
    exact(&replaced, &field(26, b"new"));
    replaced.clear();
    exact(&replaced, &[]);
}

#[test]
fn verified_child_outlives_first_materialization_and_can_be_transferred() {
    for n in [0, 1, 30, 200, 8192] {
        let body = vec![0x41; n];
        let value = if n == 0 { vec![] } else { field(18, &body) };
        let encoded = field(26, &value);
        let mut request = SimpleRequest::parse(&encoded).unwrap();
        let child = request.payload_opt().unwrap();
        let bytes = child.body();
        assert_eq!(bytes, body);
        assert!(pending(&request));
        let _ = child.r#type();
        assert!(built(&request));
        assert_eq!(bytes, child.body());
        assert_eq!(bytes, request.payload().body());
        exact(&request, &encoded);
        request.clear_payload();
        assert!(!request.has_payload());
        exact(&request, &[]);
        let fresh = Payload::parse(&value).unwrap();
        assert!(pending(&fresh));
        request.set_payload(fresh);
        exact(&request, &encoded);
        let copied = request.clone();
        request.payload_mut().set_body(b"new".as_slice());
        assert_eq!(copied.payload().body(), body);
        assert_eq!(request.payload().body(), b"new");
        let mut fresh = SimpleRequest::parse(&encoded).unwrap();
        assert!(pending(&fresh));
        fresh.clear_payload();
        assert!(fresh.payload_opt().is_none());
        assert!(fresh.payload().body().is_empty());
        exact(&fresh, &[]);
    }
}

#[test]
fn transfer_and_edit_children_through_arrays_and_maps() {
    use grpc::load_balancer_stats_response::RpcsByPeer;
    use grpc::{LoadBalancerStatsResponse, ResponseParameters, StreamingOutputCallRequest};
    let mut parent = StreamingOutputCallRequest::new();
    for i in 1..=3 {
        let part = ResponseParameters::parse(&[8, i]).unwrap();
        assert!(pending(&part));
        parent.response_parameters_mut().push(part);
    }
    let copy = parent.clone();
    parent
        .response_parameters_mut()
        .get_mut(1)
        .unwrap()
        .set_size(7);
    assert_eq!(parent.response_parameters().get(1).unwrap().size(), 7);
    assert_eq!(copy.response_parameters().get(1).unwrap().size(), 2);
    let mut outer = LoadBalancerStatsResponse::new();
    let entry = field(10, &[10, 1, b'a', 16, 1]);
    let stats = RpcsByPeer::parse(&entry).unwrap();
    assert_eq!(stats.rpcs_by_peer().get("a"), Some(1));
    let stats = RpcsByPeer::parse(&entry).unwrap();
    assert!(pending(&stats));
    outer.rpcs_by_method_mut().insert("m", stats);
    assert_eq!(
        outer
            .rpcs_by_method()
            .get("m")
            .unwrap()
            .rpcs_by_peer()
            .get("a"),
        Some(1)
    );
    let parsed = LoadBalancerStatsResponse::parse(&outer.serialize().unwrap()).unwrap();
    outer.clear();
    assert_eq!(
        parsed
            .rpcs_by_method()
            .get("m")
            .unwrap()
            .rpcs_by_peer()
            .get("a"),
        Some(1)
    );
}

#[test]
fn shared_materialization_retains_borrowed_slices() {
    for n in [1, 60] {
        let bytes = field(10, b"fixed8xx").repeat(n);
        let nested = field(26, &field(18, &vec![7; n]));
        let msg = Batch::parse(&bytes).unwrap();
        let owner = SimpleRequest::parse(&nested).unwrap();
        let view = msg.values();
        let child = owner.payload();
        let old = child.body();
        assert!(pending(&msg) && pending(&owner));
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                for _ in 0..32 {
                    assert_eq!(msg.as_view().values().len(), n);
                    assert_eq!(owner.as_view().payload().body().len(), n);
                }
            });
            scope.spawn(|| {
                start.wait();
                for _ in 0..32 {
                    exact(&msg.clone(), &bytes);
                    exact(&owner.clone(), &nested);
                }
            });
            scope.spawn(|| {
                start.wait();
                for _ in 0..32 {
                    assert_eq!(child.body(), vec![7; n]);
                    assert_eq!(msg.values().iter().count(), n);
                    let _ = child.r#type();
                }
            });
            start.wait();
            for _ in 0..16 {
                assert_eq!(old.len(), n);
                assert!(view.iter().all(|item| item == b"fixed8xx"));
            }
        });
        assert!(built(&msg) && built(&owner));
        assert_eq!(old, vec![7; n]);
    }
}

#[cfg(not(feature = "fixed-kernel"))]
#[test]
fn repeated_view_requires_bytes_or_string() {
    use protobuf::__internal::runtime::OwnedMessageInner;
    let mut inner = OwnedMessageInner::<Batch>::new();
    assert!(inner.try_load_fresh(&field(10, b"ok")));
    let plain = inner.repeated_bytes::<ProtoBytes>(0).unwrap();
    assert_eq!(plain.iter().next(), Some(b"ok".as_slice()));
    assert!(inner.repeated_bytes::<i32>(0).is_none());
}

#[test]
fn long_fields_survive_partial_merges_and_independent_edits() {
    use grpc::SimpleResponse;
    let nested = field(18, b"payload with separate ownership");
    let wire = [
        field(10, &nested),
        field(18, b"first long username"),
        field(50, &[b'h'; 128]),
    ]
    .concat();
    let mut from_wire = SimpleResponse::parse(&wire).unwrap();
    assert!(pending(&from_wire));
    let mut ordinary = SimpleResponse::new();
    ordinary.merge_from_bytes(&wire).unwrap();

    // Commit the complete first field before rejecting truncated OAuth scope.
    let partial = [field(18, b"another long username"), vec![26, 4, 1]].concat();
    for owner in [&mut from_wire, &mut ordinary] {
        assert!(owner.merge_from_bytes(&partial).is_err());
        let name = if FIXED { "first" } else { "another" };
        assert_eq!(*owner.username(), *format!("{name} long username"));
    }
    exact(&from_wire, &ordinary.serialize().unwrap());
    let copy = from_wire.clone();
    from_wire.set_hostname("");
    from_wire.clear_payload();
    from_wire.set_username("final");
    exact(&from_wire, &field(18, b"final"));
    drop(from_wire);
    exact(&copy, &ordinary.serialize().unwrap());
}

#[path = "verified/differential.rs"]
mod differential;
