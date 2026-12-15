// Reuse PK-33h's sampling, lifetime checks and generated Large reader.
trait Child: Driver {
    fn write(&self) -> Vec<u8>;
    fn edit(&mut self);
}

fn branch(id: u64, label: &[u8], leaf: Option<(i32, i32, bool)>) -> u64 {
    let value = leaf.map_or(0, |(x, y, on)| 1 ^ x as u64 ^ y as u64 ^ ((on as u64) << 8));
    id ^ bytes(label) ^ value
}

impl Driver for native::Nested {
    type Record = native::Branch;
    fn parse_input(input: &[u8], owner: Option<&Bytes>) -> Self {
        match owner {
            Some(b) => Self::parse_bytes(b.clone()).unwrap(),
            None => Self::parse(input).unwrap(),
        }
    }
    fn first(&self) -> Option<Self::Record> {
        self.children().get(0).map(|r| native::Branch::clone(&r))
    }
    fn read(&self) -> u64 {
        let read = |r: &native::Branch| {
            branch(
                r.id(),
                r.label().as_bytes(),
                r.leaf_opt().map(|v| (v.x(), v.y(), v.on())),
            )
        };
        let mut total = bytes(self.name().as_bytes());
        for b in [self.left_opt(), self.right_opt()].into_iter().flatten() {
            total = total.wrapping_add(read(b));
        }
        for b in self.children().iter() {
            total = total.wrapping_add(read(&b));
        }
        total
    }
}

impl Driver for peer::Nested {
    type Record = peer::Branch;
    fn parse_input(input: &[u8], owner: Option<&Bytes>) -> Self {
        match owner {
            Some(b) => Self::decode(b.clone()).unwrap(),
            None => Self::decode(input).unwrap(),
        }
    }
    fn first(&self) -> Option<Self::Record> {
        self.children.first().cloned()
    }
    fn read(&self) -> u64 {
        let mut total = bytes(self.name.as_bytes());
        for r in self.left.iter().chain(&self.right).chain(&self.children) {
            total = total.wrapping_add(branch(
                r.id,
                r.label.as_bytes(),
                r.leaf.as_ref().map(|v| (v.x, v.y, v.on)),
            ));
        }
        total
    }
}

fn encode(m: &impl Serialize) -> Vec<u8> {
    let mut out = Vec::new();
    m.encode(&mut out).unwrap();
    out
}
impl Child for native::Large {
    fn write(&self) -> Vec<u8> {
        encode(self)
    }
    fn edit(&mut self) {
        let mut it = self.records_mut().iter_mut();
        while let Some(mut r) = it.next() {
            r.r#where_mut().set_x(-123);
        }
    }
}
impl Child for native::Nested {
    fn write(&self) -> Vec<u8> {
        encode(self)
    }
    fn edit(&mut self) {
        self.left_mut().leaf_mut().set_x(-123);
        self.right_mut().leaf_mut().set_x(-123);
        let mut it = self.children_mut().iter_mut();
        while let Some(mut r) = it.next() {
            r.leaf_mut().set_x(-123);
        }
    }
}
impl Child for peer::Large {
    fn write(&self) -> Vec<u8> {
        self.encode_to_vec()
    }
    fn edit(&mut self) {
        for r in &mut self.records {
            r.r#where.get_or_insert_default().x = -123;
        }
    }
}
impl Child for peer::Nested {
    fn write(&self) -> Vec<u8> {
        self.encode_to_vec()
    }
    fn edit(&mut self) {
        for b in self
            .left
            .iter_mut()
            .chain(&mut self.right)
            .chain(&mut self.children)
        {
            b.leaf.get_or_insert_default().x = -123;
        }
    }
}

fn child_input(raw: &[u8], name: &str) -> Vec<u8> {
    let Some((family, kind)) = name.split_once('-') else {
        return raw.to_vec();
    };
    let adjust = |i: usize, f: &mut Option<peer::Leaf>| {
        assert!(f.is_some());
        match kind {
            "none" | "bare" => *f = None,
            "empty" => *f = Some(peer::Leaf::default()),
            "sparse" if i % 10 != 9 => *f = None,
            "sparse" | "leaf" => (),
            _ => panic!("unknown case"),
        }
    };
    if family == "nested" {
        let mut m = peer::Nested::decode(raw).unwrap();
        assert_eq!(m.children.len(), 8);
        for (i, r) in m
            .left
            .iter_mut()
            .chain(&mut m.right)
            .chain(&mut m.children)
            .enumerate()
        {
            adjust(i, &mut r.leaf);
        }
        m.encode_to_vec()
    } else {
        assert_eq!(family, "large");
        let mut m = peer::Large::decode(raw).unwrap();
        for (i, r) in m.records.iter_mut().enumerate() {
            adjust(i, &mut r.r#where);
            if matches!(kind, "bare" | "leaf") {
                r.name.clear();
                r.note.clear();
                r.counts.clear();
            }
        }
        m.encode_to_vec()
    }
}

fn verify<A: Child + Clone, B: Child>(buf: &[u8])
where
    A::Record: Serialize,
    B::Record: Message,
{
    for shared in [false, true] {
        let owner = shared.then(|| Bytes::copy_from_slice(buf));
        let mut a = A::parse_input(buf, owner.as_ref());
        let mut b = B::parse_input(buf, owner.as_ref());
        drop(owner);
        let saved = a.first().unwrap();
        let expected = b.first().unwrap();
        let copy = a.clone();
        assert_eq!(a.write(), buf);
        assert_eq!(b.write(), buf);
        assert_eq!(a.read(), b.read());
        a.edit();
        b.edit();
        assert_eq!(a.write(), b.write());
        assert_eq!(a.read(), b.read());
        drop((a, b));
        assert_eq!(copy.write(), buf);
        drop(copy);
        assert_eq!(encode(&saved), expected.encode_to_vec());
    }
}

#[cfg(feature = "observe")]
fn reflect(name: &str, id: u32, wire: &[u8], expected: &[u8]) {
    let pool = std::sync::Arc::new(
        pbrs::DescriptorPool::from_file_descriptor_set(native::FILE_DESCRIPTOR_SET).unwrap(),
    );
    let desc = pool.get_message(name).unwrap();
    let msg = pbrs::DynamicMessage::parse_with_pool(desc, Some(pool), wire).unwrap();
    assert_eq!(msg.has(id), !wire.is_empty());
    assert_eq!(encode(&msg), expected);
}

fn verify_children() {
    macro_rules! check {
        ($ty:ident,$id:literal,$get:ident,$has:ident,$opt:ident,$set:ident,$clear:ident,$edit:ident) => {
            let tag = ($id << 3) | 2;
            for (wire, canonical) in [
                (vec![], vec![]),
                (vec![tag, 0], vec![tag, 0]),
                (vec![tag, 2, 8, 1, tag, 2, 16, 2], vec![tag, 4, 8, 1, 16, 2]),
                (vec![tag, 2, 8, 1, tag, 0], vec![tag, 2, 8, 1]),
                (vec![tag, 4, 8, 1, 120, 7], vec![tag, 4, 8, 1, 120, 7]),
            ] {
                let b = peer::$ty::decode(&wire[..]).unwrap();
                #[cfg(feature = "observe")]
                reflect(concat!("bench.", stringify!($ty)), $id, &wire, &canonical);
                for mut a in [
                    native::$ty::parse(&wire).unwrap(),
                    native::$ty::parse_bytes(Bytes::copy_from_slice(&wire)).unwrap(),
                ] {
                    assert_eq!(a.$has(), b.$get.is_some());
                    assert_eq!(
                        a.$opt().map(|v| (v.x(), v.y(), v.on())),
                        b.$get.as_ref().map(|v| (v.x, v.y, v.on))
                    );
                    assert_eq!(a.$get().x(), b.$get.as_ref().map_or(0, |v| v.x));
                    assert_eq!(encode(&a), canonical);
                    let copied = a.clone();
                    a.$clear();
                    assert!(!a.$has() && encode(&a).is_empty());
                    a.$set(native::Leaf::default());
                    assert_eq!(encode(&a), [tag, 0]);
                    a.$edit().set_x(4);
                    assert_eq!(encode(&a), [tag, 2, 8, 8]);
                    assert_eq!(encode(&copied), canonical);
                    // Prost drops the unknown tag 15.
                    if !wire.ends_with(&[120, 7]) {
                        assert_eq!(b.encode_to_vec(), canonical);
                    }
                }
            }
            for bad in [vec![tag, 1, 8], vec![tag, 2, 8, 1, tag, 1, 16]] {
                assert!(native::$ty::parse(&bad).is_err());
                assert!(native::$ty::parse_bytes(Bytes::copy_from_slice(&bad)).is_err());
                assert!(peer::$ty::decode(&bad[..]).is_err());
            }
        };
    }
    check!(
        Branch, 3, leaf, has_leaf, leaf_opt, set_leaf, clear_leaf, leaf_mut
    );
    check!(
        Record,
        6,
        r#where,
        has_where,
        r#where_opt,
        set_where,
        clear_where,
        r#where_mut
    );
    #[cfg(feature = "observe")]
    {
        let mut link = native::Link::default();
        assert!(!link.has_next());
        link.next_mut().next_mut();
        let wire = encode(&link);
        assert_eq!(wire, [10, 2, 10, 0]);
        assert_eq!(native::Link::parse(&wire).unwrap(), link);
        assert_eq!(peer::Link::decode(&wire[..]).unwrap().encode_to_vec(), wire);
        reflect("bench.Link", 1, &wire, &wire);
    }
}

fn measure<T: Child>(input: &[u8], shared: bool, op: &str, n: usize) {
    if !matches!(op, "cached" | "forward" | "edit") {
        return exercise::<T>(input, shared, op, n);
    }
    let source = shared.then(|| Bytes::copy_from_slice(input));
    let owner = source.clone();
    let parse = || T::parse_input(black_box(input), black_box(owner.as_ref()));
    match op {
        "cached" => sample(
            n,
            1,
            || {
                let m = parse();
                black_box(m.read());
                m
            },
            |m| {
                black_box(m.read());
            },
        ),
        "forward" => sample(
            n,
            1,
            || (),
            |_| {
                black_box(black_box(parse()).write());
            },
        ),
        "edit" => sample(
            n,
            1,
            || (),
            |_| {
                let mut m = black_box(parse());
                black_box(m.read());
                m.edit();
                black_box(m.write());
            },
        ),
        _ => unreachable!(),
    }
}

fn main() {
    let args: Vec<_> = env::args().collect();
    let load = |name: &str| fs::read(PathBuf::from(&args[1]).join(format!("{name}.pb"))).unwrap();
    if args[2] == "check" {
        let large = load("large");
        let nested = load("nested");
        check_packed(&load("numbers"), &large);
        preflight(&large);
        verify_children();
        for suffix in ["", "-none", "-empty", "-sparse", "-leaf", "-bare"] {
            verify::<native::Large, peer::Large>(&child_input(&large, &format!("large{suffix}")));
            if !matches!(suffix, "-leaf" | "-bare") {
                verify::<native::Nested, peer::Nested>(&child_input(
                    &nested,
                    &format!("nested{suffix}"),
                ));
            }
        }
        println!("{:?}", native::sizes());
        return;
    }
    let case = &args[2];
    let family = case.split('-').next().unwrap();
    let input = child_input(&load(family), case);
    let (src, op) = args[3].split_once('-').unwrap();
    let shared = src == "shared";
    assert!(shared || src == "slice");
    let n = args[4].parse().unwrap();
    match (family, args[5].as_str()) {
        ("large", "pbrs") => measure::<native::Large>(&input, shared, op, n),
        ("large", "prost") => measure::<peer::Large>(&input, shared, op, n),
        ("nested", "pbrs") => measure::<native::Nested>(&input, shared, op, n),
        ("nested", "prost") => measure::<peer::Nested>(&input, shared, op, n),
        _ => panic!("unknown driver"),
    }
}
