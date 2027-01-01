use super::*;
use gm2::GoogleMessage2 as Grouped;
use gm12::GoogleMessage1 as Old;
use gm13::GoogleMessage1 as New;
use grpc::load_balancer_stats_response::RpcsByPeer;

fn compare<T: protobuf::Message + UpbGetMessagePtr>(wire: &[u8]) -> Option<bool> {
    let mut eager = T::default();
    let merged = eager.merge_from_bytes(wire);
    let direct = T::parse(wire);
    assert_eq!(
        direct.is_ok(),
        merged.is_ok(),
        "{} accepted {:?} differently",
        std::any::type_name::<T>(),
        wire
    );
    let direct = direct.ok()?;
    let was_pending = pending(&direct);
    if FIXED {
        eager = changed(&eager);
    }
    let expected = eager.serialize().unwrap();
    if was_pending && !FIXED {
        assert_eq!(
            wire,
            expected,
            "noncanonical pending {}",
            std::any::type_name::<T>()
        );
    }
    normal(&direct, &expected);
    let _ = direct.get_ptr(Private);
    normal(&direct, &expected);
    Some(was_pending)
}
/// The result of `compare` for input that is not in canonical form.
const ODD: Option<bool> = Some(FIXED);
fn vint(mut n: u64) -> Vec<u8> {
    let mut v = Vec::new();
    while n >= 128 {
        v.push((n as u8) | 128);
        n >>= 7;
    }
    v.push(n as u8);
    v
}
fn scalar(n: u32, v: u64) -> Vec<u8> {
    [vint(u64::from(n) << 3), vint(v)].concat()
}
fn len(n: u32, b: &[u8]) -> Vec<u8> {
    [
        vint((u64::from(n) << 3) + 2),
        vint(b.len() as u64),
        b.to_vec(),
    ]
    .concat()
}
fn fixed(n: u32, b: &[u8]) -> Vec<u8> {
    [
        vint((u64::from(n) << 3) + if b.len() == 4 { 5 } else { 1 }),
        b.to_vec(),
    ]
    .concat()
}
#[test]
fn official_corpus() {
    macro_rules! check {
        ($ty:ty, $file:literal) => {
            compare::<$ty>(include_bytes!(concat!(
                "../../../corpora/payloads/google-messages/",
                $file,
                ".bin"
            )))
            .unwrap()
        };
    }
    check!(Old, "gm1_proto2/tiny");
    check!(Old, "gm1_proto2/typical");
    check!(New, "gm1_proto3/tiny");
    check!(New, "gm1_proto3/typical");
    check!(Grouped, "gm2/tiny");
    check!(Grouped, "gm2/typical");
}

#[test]
fn required_defaults_and_replacement() {
    for missing in [
        &[][..],
        &[10, 0],
        &[16, 0, 24, 0],
        &[10, 0, 16, 0, 16, 0],
        &[10, 0, 24, 0, 24, 0],
    ] {
        assert_eq!(compare::<Old>(missing), None);
    }
    for value in [b"".as_slice(), b"abc", b"\xff"] {
        let mut wire = [field(10, value), scalar(2, 0), scalar(3, 0)].concat();
        assert_eq!(compare::<Old>(&wire), Some(true));
        let mut msg = Old::parse(&wire).unwrap();
        assert!(msg.has_field1());
        assert_eq!(msg.field1_opt().unwrap().as_bytes(), value);
        assert_eq!(msg.field129().as_bytes(), b"xxxxxxxxxxxxxxxxxxxxx");
        assert!(msg.field129_opt().is_none());
        assert!(pending(&msg));
        msg.clear_field1();
        assert!(!msg.has_field1());
        let mut tree = Old::new();
        tree.merge_from_bytes(&wire).unwrap();
        tree.clear_field1();
        assert_eq!(msg.serialize().ok(), tree.serialize().ok());
        msg.set_field1("ok");
        wire = [field(10, b"ok"), scalar(2, 0), scalar(3, 0)].concat();
        exact(&msg, &wire);
        msg.set_field129("");
        wire.extend(len(129, b""));
        exact(&msg, &wire);
        let mut msg = Old::parse(&wire).unwrap();
        assert_eq!(msg.field129_opt().unwrap().as_bytes(), b"");
        msg.clear_field129();
        assert_eq!(msg.field129().as_bytes(), b"xxxxxxxxxxxxxxxxxxxxx");
    }
}

#[test]
fn a_single_string_keeps_presence_and_independent_owners_after_materialization() {
    // Include the last inline frame, the first shared frame and each
    // transition in the length prefix up to three bytes.
    for n in [0, 1, 14, 15, 24, 25, 127, 128, 16_383, 16_384] {
        let value = vec![b'x'; n];
        let wire = len(1, &value);
        let mut msg = Grouped::parse(&wire).unwrap();
        assert!(pending(&msg));
        let copy = msg.clone();
        let view = msg.field1().as_bytes();
        let _ = msg.get_ptr(Private);
        assert_eq!(view, value);
        assert!(msg.has_field1());
        exact(&msg, &wire);
        msg.set_field1("replacement");
        exact(&msg, &len(1, b"replacement"));
        drop(msg);
        assert!(copy.has_field1());
        exact(&copy, &wire);
        assert_eq!(copy.field1().as_bytes(), value);
    }
}

#[test]
fn editing_a_verified_tree_preserves_sparse_slots_and_merge_semantics() {
    let child = [
        fixed(21, &u64::MAX.to_le_bytes()),
        fixed(203, &123u32.to_le_bytes()),
        len(205, &[b'c'; 32]),
        scalar(300, u64::MAX),
    ]
    .concat();
    let wire = [
        len(1, &[b'a'; 48]),
        scalar(2, u64::MAX),
        len(5, &[1; 16]),
        len(15, &child),
        len(129, &[b'z'; 72]),
        scalar(280, 1),
    ]
    .concat();
    let mut msg = New::parse(&wire).unwrap();
    assert!(pending(&msg));
    let copy = msg.clone();
    let mut eager = New::new();
    eager.merge_from_bytes(&wire).unwrap();
    for value in [&mut msg, &mut eager] {
        value.field15_mut().set_field203(0);
        assert_eq!(value.field15().field300(), u64::MAX);
        assert_eq!(value.field2(), -1);
        assert_eq!(value.field280(), 1);
        // A merge can replace the same field twice and clear implicit
        // presence, even when the original frame had only unique fields.
        let more = [len(1, b"new"), len(1, b""), scalar(280, 0), len(5, &[2; 8])].concat();
        value.merge_from_bytes(&more).unwrap();
        assert_eq!(value.field5().len(), 3);
        assert!(value.field1().as_bytes().is_empty());
        assert_eq!(value.field280(), 0);
    }
    exact(&msg, &eager.serialize().unwrap());
    exact(&copy, &wire);
}

#[test]
fn a_few_edits_leave_the_rest_of_the_frame_alone() {
    let child = |n| [scalar(1, n), len(15, &[b'c'; 60])].concat();
    let wire = [
        len(1, &[b'a'; 48]),
        scalar(2, 5),
        len(5, &[1; 16]),
        len(15, &child(9)),
        len(129, &[b'z'; 72]),
    ]
    .concat();
    let mut msg = New::parse(&wire).unwrap();
    // Asking for mutable access changes nothing by itself.
    let _ = protobuf::AsMut::as_mut(&mut msg);
    assert!(pending(&msg) && pending(&msg.clone()));
    msg.field15_mut().set_field1(300);
    msg.set_field2(0);
    msg.set_field9("new");
    let copy = msg.clone();
    msg.field15_mut().set_field1(0);
    msg.set_field129("");
    let expect = |child: &[u8], tail: &[u8]| {
        let head = [len(1, &[b'a'; 48]), len(5, &[1; 16]), len(9, b"new")].concat();
        [&head, &len(15, child), tail].concat()
    };
    exact(&copy, &expect(&child(300), &len(129, &[b'z'; 72])));
    exact(&msg, &expect(&len(15, &[b'c'; 60]), b""));
    // Readers see the edits together with the untouched fields.
    let view = msg.as_view();
    assert_eq!((view.field2(), view.field9().as_bytes()), (0, &b"new"[..]));
    assert_eq!(view.field15().field15().as_bytes(), [b'c'; 60]);
    assert!(view.field5().iter().eq([0x0101_0101_0101_0101; 2]));
    assert!(view.field129().as_bytes().is_empty());
    // An edited message can move into another one, or be replaced.
    let mut parent = New::parse(&wire).unwrap();
    parent.set_field15(copy.field15());
    assert_eq!(parent.field15().field1(), 300);
    msg.copy_from(&parent);
    drop(parent);
    assert_eq!(msg.field15().field1(), 300);
    msg.clear_and_parse(&wire).unwrap();
    exact(&msg, &wire);
    msg.field15_mut().set_field1(1);
    msg.clear();
    exact(&msg, b"");
}

#[test]
fn sorted_nested_and_sparse_fields() {
    let mut msg = Old::new();
    msg.set_field1("ok");
    msg.set_field2(-1);
    msg.set_field3(0);
    msg.set_field4("x");
    msg.set_field7("y");
    msg.set_field9("z");
    msg.field15_mut().set_field15("child");
    msg.set_field18("here");
    msg.set_field129("sparse");
    let bytes = msg.serialize().unwrap();
    assert_eq!(compare::<Old>(&bytes), Some(true));
    let mut read = Old::parse(&bytes).unwrap();
    assert!(read.has_field15());
    let child = read.field15_opt().unwrap();
    let text = child.field15();
    assert_eq!(text.as_bytes(), b"child");
    assert_eq!(read.field18().as_bytes(), b"here");
    assert!(pending(&read));
    assert_eq!(read.field129().as_bytes(), b"sparse");
    assert_eq!(text.as_bytes(), b"child");
    read.field15_mut().set_field15("updated");
    assert_eq!(read.field15().field15().as_bytes(), b"updated");
    read.clear_field15();
    assert!(!read.has_field15());
    assert!(!read.field15().has_field15());
    let duplicate = [bytes.clone(), bytes.clone()].concat();
    assert_eq!(compare::<Old>(&duplicate), ODD);
}

#[test]
fn scalar_widths_defaults_packing() {
    let vals = [
        0,
        1,
        2,
        127,
        128,
        129,
        16383,
        16384,
        (1 << 28) - 1,
        1 << 28,
        i32::MAX as u64,
        1 << 31,
        u32::MAX as u64,
        1 << 32,
        1 << 56,
        1 << 63,
        i32::MIN as u64,
        (-2i32) as u64,
        (-1i32) as u64,
    ];
    for v in vals {
        for n in [2, 22, 30, 280] {
            let wire = scalar(n, v);
            compare::<New>(&wire).unwrap();
            let mut padded = wire;
            *padded.last_mut().unwrap() |= 128;
            padded.push(0);
            if padded.len() <= 10 {
                assert_eq!(compare::<New>(&padded), ODD);
            }
        }
        let fixed64 = fixed(5, &v.to_le_bytes());
        assert_eq!(compare::<New>(&fixed64), ODD);
        let packed = len(5, &v.to_le_bytes());
        assert_eq!(compare::<New>(&packed), Some(true));
        assert_eq!(compare::<New>(&packed.repeat(2)), ODD);
        let both = [fixed64, packed].concat();
        assert_eq!(compare::<New>(&both), ODD);
        let mut old = vec![10, 0, 16, 1, 24, 0];
        old.extend(&both);
        compare::<Old>(&old).unwrap();
    }
    assert_eq!(compare::<New>(&len(5, &[])), ODD);
    for v in [
        0u32,
        1,
        (-0.0f32).to_bits(),
        f32::INFINITY.to_bits(),
        f32::NAN.to_bits(),
        0xff90_abcd,
    ] {
        let wire = fixed(25, &v.to_le_bytes());
        assert_eq!(compare::<Grouped>(&wire), Some(true));
    }
}

#[test]
fn groups_and_required_children() {
    let begin = vec![83];
    let end = vec![84];
    let mut group = [
        begin.clone(),
        fixed(11, &1.0f32.to_le_bytes()),
        scalar(15, 42),
        end.clone(),
    ]
    .concat();
    assert_eq!(compare::<Grouped>(&group.repeat(3)), Some(true));
    let mut parent = Grouped::parse(&group.repeat(3)).unwrap();
    let original = parent.clone();
    assert_eq!(parent.group1().get(1).unwrap().field15(), 42);
    parent.group1_mut().get_mut(1).unwrap().set_field15(43);
    assert_eq!(parent.group1().get(1).unwrap().field15(), 43);
    assert_eq!(original.group1().get(1).unwrap().field15(), 42);
    let invalid = [begin, scalar(15, 42), end].concat();
    assert_eq!(compare::<Grouped>(&invalid), None);
    group.extend(&invalid);
    assert_eq!(compare::<Grouped>(&group), None);
}

#[test]
fn maps_preserve_values_and_order() {
    for keys in [
        "a",
        "abc",
        "cba",
        "aab",
        "aba",
        "acb",
        "acbd",
        "abcdefghijklmno",
        "onmlkjihgfedcba",
    ] {
        let mut wire = vec![];
        for (i, key) in keys.bytes().enumerate() {
            let entry = [len(1, &[key]), scalar(2, i as u64 + 1)].concat();
            wire.extend(len(1, &entry));
        }
        compare::<RpcsByPeer>(&wire).unwrap();
        let mut parsed = RpcsByPeer::parse(&wire).unwrap();
        for (i, key) in keys.char_indices().rev() {
            let s = key.to_string();
            assert_eq!(
                parsed.rpcs_by_peer().get(s.as_str()),
                Some((keys.rfind(key).unwrap() + 1) as i32)
            );
            if i == 0 {
                parsed.rpcs_by_peer_mut().insert(s.as_str(), 44);
            }
        }
    }
    for entry in [
        vec![],
        vec![10, 0],
        vec![16, 0],
        vec![10, 0, 16, 0],
        vec![16, 0, 10, 0],
        vec![10, 1, 65, 10, 1, 66, 16, 0],
    ] {
        compare::<RpcsByPeer>(&len(1, &entry)).unwrap();
    }
}

#[test]
fn variable_views_original_copy_and_mutation() {
    for n in [1, 2, 3, 4, 8, 40, 1024] {
        for tag in [10, 18] {
            let mut wire = Vec::new();
            let mut items = Vec::new();
            for i in 0..n {
                let w = [0, 1, 2, 31, 127, 128, 252, 300][i % 8];
                let mut payload = vec![b'a' + (i % 26) as u8; w];
                if tag == 18 && w >= 2 {
                    payload[..2].copy_from_slice("λ".as_bytes());
                }
                if tag == 10 && w >= 1 {
                    payload[0] = 0xff;
                }
                wire.extend(field(tag, &payload));
                items.push(payload);
            }
            assert_eq!(compare::<Batch>(&wire), Some(true));
            let mut source = Batch::parse(&wire).unwrap();
            let mut dest = Batch::new();
            if tag == 10 {
                let view = source.values();
                assert_eq!(view.get(usize::MAX), None);
                assert_eq!(view.len(), n);
                assert!(view.iter().eq(items.iter().map(Vec::as_slice)));
                assert!(view.iter().eq(source.as_view().values()));
                dest.set_values(view);
                source.values_mut().set(n - 1, b"new".as_slice());
            } else {
                let view = source.labels();
                assert_eq!(view.get(usize::MAX), None);
                assert_eq!(view.len(), n);
                assert!(
                    view.iter()
                        .map(|p| p.as_bytes())
                        .eq(items.iter().map(Vec::as_slice))
                );
                assert!(view.iter().eq(source.as_view().labels()));
                dest.set_labels(view);
                source.labels_mut().set(n - 1, "new");
            }
            drop(source);
            exact(&dest, &wire);
        }
    }
    for wire in [
        vec![10, 0, 18, 0, 10, 0, 18, 0],
        vec![10, 1, 1, 10, 1, 2, 10, 1, 3, 10, 129, 0, 4],
        vec![10, 1, 1, 10, 1, 2, 10, 1, 3, 138, 0, 1, 4],
        vec![10, 0, 26, 1, 7, 26, 0],
    ] {
        assert_eq!(compare::<Batch>(&wire), ODD);
    }
    // Another field may follow a list at the start of a frame.
    let wire = [10, 1, 0, 10, 1, 2, 10, 0, 10, 2, 1, 2, 26, 1, 3];
    assert_eq!(compare::<Batch>(&wire), Some(true));
}

#[test]
fn equality_with_different_map_orders_uses_semantic_comparison() {
    let entry = |key, value| len(1, &[len(1, &[key]), scalar(2, value)].concat());
    let a = entry(b'a', 1);
    let b = entry(b'b', 2);
    let first = RpcsByPeer::parse(&[&a[..], &b].concat()).unwrap();
    let second = RpcsByPeer::parse(&[&b[..], &a].concat()).unwrap();
    let changed = RpcsByPeer::parse(&[&a[..], &entry(b'b', 3)].concat()).unwrap();
    assert!(pending(&first) && pending(&second) && pending(&changed));
    assert!(protobuf::message_eq(
        &first.as_view(),
        &first.clone().as_view()
    ));
    assert!(pending(&first));
    assert!(protobuf::message_eq(&first.as_view(), &second.as_view()));
    assert!(!protobuf::message_eq(&first.as_view(), &changed.as_view()));
}

#[test]
fn a_short_run_cannot_forward_padded_headers() {
    let expected = [10, 1, 1, 10, 2, 2, 3];
    for wire in [
        &[138, 0, 1, 1, 10, 2, 2, 3][..],
        &[10, 129, 0, 1, 10, 2, 2, 3],
        &[10, 1, 1, 138, 0, 2, 2, 3],
        &[10, 1, 1, 10, 130, 0, 2, 3],
    ] {
        let value = Batch::parse(wire).unwrap();
        assert!(built(&value));
        normal(&value, &expected);
        assert!(value.values().iter().eq([&[1][..], &[2, 3]]));
    }
}

#[test]
fn interleaved_large_values_normalize_a_padded_first_length() {
    // The length grows from two bytes to three at 16 KiB.
    for (len, header) in [(16_383, &[255, 127][..]), (16_384, &[128, 128, 1])] {
        let payload = vec![0xff; len];
        let mut wire = vec![10];
        wire.extend_from_slice(header);
        *wire.last_mut().unwrap() |= 128;
        wire.push(0);
        wire.extend_from_slice(&payload);
        wire.extend([18, 1, b'x', 10]);
        wire.extend_from_slice(header);
        wire.extend_from_slice(&payload);
        let value = Batch::parse(&wire).unwrap();
        let mut expected = Vec::new();
        for _ in 0..2 {
            expected.push(10);
            expected.extend_from_slice(header);
            expected.extend_from_slice(&payload);
        }
        expected.extend([18, 1, b'x']);
        normal(&value, &expected);
        assert!(value.values().iter().eq([payload.as_slice(); 2]));
    }
}

#[test]
fn interleaved_fields_keep_valid_prefixes_and_independent_edits() {
    // The second bytes value has a padded tag and length. The same byte
    // sequence would be invalid in the adjacent UTF-8 field.
    let mut wire = [
        10, 2, 255, 254, 18, 2, b'a', b'b', 0x8a, 0, 0x82, 0, 253, 252, 18, 2, b'c', b'd',
    ];
    let expected = [
        10, 2, 255, 254, 10, 2, 253, 252, 18, 2, b'a', b'b', 18, 2, b'c', b'd',
    ];
    for tail in [&[18, 2, 255, 254][..], &[10, 2, 1], &[0x8a]] {
        let broken = [wire.as_slice(), tail].concat();
        assert!(Batch::parse(&broken).is_err());
        let mut prefix = Batch::new();
        assert!(prefix.merge_from_bytes(&broken).is_err());
        exact(&prefix, if FIXED { b"" } else { &expected });
    }

    let mut source = Batch::parse(&wire).unwrap();
    wire.fill(0);
    let mut copy = source.clone();
    source.values_mut().set(1, b"changed".as_slice());
    source.labels_mut().clear();
    drop(source);
    normal(&copy, &expected);
    copy.labels_mut().set(0, "updated");
    assert_eq!(copy.values().get(1), Some([253, 252].as_slice()));
    assert_eq!(copy.labels().get(1).unwrap().as_bytes(), b"cd");
}

#[test]
fn interleaved_group_fields_survive_transfer_and_replacement() {
    use gm2::google_message2::Group1;

    let wide = [b'x'; 128];
    let input = [
        fixed(11, &1.0f32.to_le_bytes()),
        len(14, b"left"),
        scalar(15, 1),
        vec![0xb2, 0x81, 0, 0], // padded field 22, empty string
        len(14, b"next"),
        len(22, &wide),
    ]
    .concat();
    let child = Group1::parse(&input).unwrap();
    drop(input);
    let fields = [
        len(127, b"a"),
        len(128, b"b"),
        len(127, b"c"),
        len(128, b"d"),
    ];
    let mut parent = Grouped::parse(&fields.concat()).unwrap();
    // Consuming the child transfers its arrays to the parent arena.
    parent.group1_mut().push(child);
    let copy = parent.clone();
    let mut groups = parent.group1_mut();
    groups.get_mut(0).unwrap().field14_mut().set(0, "new");
    let edited = parent.group1().get(0).unwrap();
    assert_eq!(edited.field14().get(0).unwrap().as_bytes(), b"new");
    drop(parent);
    let expected = [
        vec![83],
        fixed(11, &1.0f32.to_le_bytes()),
        len(14, b"left"),
        len(14, b"next"),
        scalar(15, 1),
        len(22, b""),
        len(22, &wide),
        vec![84],
        len(127, b"a"),
        len(127, b"c"),
        len(128, b"b"),
        len(128, b"d"),
    ]
    .concat();
    normal(&copy, &expected);
}
