fn main() {
    let mut args = std::env::args().skip(1);
    let backend = args.next().unwrap();
    let op = args.next().unwrap();
    let len: i64 = args.next().unwrap().parse().unwrap();
    let n: u64 = args.next().unwrap().parse().unwrap();
    assert!(len >= 0 && n > 0 && args.next().is_none());

    macro_rules! pair {
        ($p:expr, $r:expr) => {{
            match backend.as_str() {
                "pbrs" => measure(n, || $p),
                "prost" => measure(n, || $r),
                _ => panic!("unexpected peer"),
            }
        }};
    }
    if op == "tags" {
        let tags = r::Tags {
            tags: (0..len).map(|i| format!("tag-{i}")).collect(),
        };
        let wire = tags.encode_to_vec();
        let native = p::Tags::parse(&wire).unwrap();
        let prost = r::Tags::decode(wire.as_slice()).unwrap();
        let copy = || {
            let mut m = p::Tags::new();
            m.tags_mut().copy_from(black_box(&native).tags());
            m
        };
        let clone = || {
            let mut m = r::Tags::default();
            m.tags.clone_from(&black_box(&prost).tags);
            m
        };
        assert_eq!(copy().serialize().unwrap(), wire);
        assert_eq!(clone(), tags);
        return pair!(copy(), clone());
    }

    let ids = r::Ids {
        ids: (0..len).map(|i| if i % 3 == 0 { -i } else { i }).collect(),
    };
    let wire = ids.encode_to_vec();
    let native = p::Ids::parse(&wire).unwrap();
    let prost = r::Ids::decode(wire.as_slice()).unwrap();
    let check = |m: &p::Ids, r: &r::Ids| {
        assert_eq!(m.ids().iter().collect::<Vec<_>>(), ids.ids);
        assert_eq!(m.serialize().unwrap(), wire);
        assert_eq!(r, &ids);
    };
    check(&native, &prost);
    let copy = |m: &mut p::Ids| m.ids_mut().copy_from(black_box(&native).ids());
    let clone = |m: &mut r::Ids| m.ids.clone_from(&black_box(&prost).ids);
    let parse = || p::Ids::parse(black_box(wire.as_slice())).unwrap();
    let decode = || r::Ids::decode(black_box(wire.as_slice())).unwrap();
    match op.as_str() {
        "copy" | "append" => {
            let append = op == "append";
            let make = || {
                let mut m = p::Ids::new();
                if append {
                    m.ids_mut()
                        .extend(black_box(ids.ids.as_slice()).iter().copied());
                } else {
                    copy(&mut m);
                }
                m
            };
            let make_prost = || {
                let mut m = r::Ids::default();
                if append {
                    m.ids.extend(black_box(ids.ids.as_slice()).iter().copied());
                } else {
                    clone(&mut m);
                }
                m
            };
            check(&make(), &make_prost());
            pair!(make(), make_prost());
        }
        "reuse" => {
            let mut m = p::Ids::new();
            let mut r = r::Ids::default();
            copy(&mut m);
            clone(&mut r);
            check(&m, &r);
            pair!(
                {
                    copy(&mut m);
                    black_box(&m);
                },
                {
                    clone(&mut r);
                    black_box(&r);
                }
            );
            check(&m, &r);
        }
        "roundtrip" => {
            let prefix = r::Ids {
                ids: vec![7, -1, 300],
            }
            .encode_to_vec();
            let replace = || {
                let mut m = p::Ids::parse(black_box(prefix.as_slice())).unwrap();
                copy(&mut m);
                m.serialize().unwrap()
            };
            let replace_prost = || {
                let mut m = r::Ids::decode(black_box(prefix.as_slice())).unwrap();
                clone(&mut m);
                m.encode_to_vec()
            };
            assert_eq!(replace(), wire);
            assert_eq!(replace_prost(), wire);
            pair!(replace(), replace_prost());
        }
        "parse" => pair!(parse(), decode()),
        "read" => {
            let read = || parse().ids().iter().sum::<i64>();
            let read_prost = || decode().ids.iter().copied().sum::<i64>();
            assert_eq!(read(), read_prost());
            pair!(read(), read_prost());
        }
        _ => panic!("unexpected operation"),
    }
}
