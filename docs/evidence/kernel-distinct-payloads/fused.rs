fn build(prefix: usize, count: usize, source: &Batch) -> Outer {
    let mut parent = Outer::default();
    for _ in 0..prefix {
        parent
            .children_mut()
            .push(Batch::parse(b"\x0a\x01z").unwrap());
    }
    for _ in 0..count {
        parent.children_mut().push(source.clone());
    }
    parent
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let data = std::fs::read(&args[1]).unwrap();
    let prefix = args[2].parse().unwrap();
    let count = args[3].parse().unwrap();
    let warm = build(prefix, count, &Batch::parse(&data).unwrap());
    assert_eq!(warm.children().len(), prefix + count);
    for i in 0..prefix + count {
        let expected = if i < prefix { &b"\x0a\x01z"[..] } else { &data };
        assert_eq!(
            warm.children().get(i).unwrap().serialize().unwrap(),
            expected
        );
    }
    drop(warm);
    let source = Batch::parse(&data).unwrap();
    measure(|| build(prefix, count, &source));
}
