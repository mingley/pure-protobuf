fn traffic<T: Child + Clone>(
    data: &[u8],
    edited: &[u8],
    shared: bool,
    library: &str,
    append: impl Fn(&T, &mut Vec<u8>),
) {
    use std::sync::atomic::Ordering::SeqCst;
    let owner = shared.then(|| Bytes::copy_from_slice(data));
    let _hold = owner.clone();
    let source = T::parse_input(data, owner.as_ref());
    black_box(source.read());
    for mode in ["default","empty","reserved"] {
        let mut dest = if mode == "reserved" { Vec::with_capacity(edited.len()) } else { Vec::new() };
        count::start();
        let mut copy = black_box(T::clone(&source));
        let cloned = count::live();
        copy.edit_values();
        let mutated = count::live();
        let calls = count::CALLS.load(SeqCst);
        let bytes = count::BYTES.load(SeqCst);
        count::mark();
        if mode == "default" {
            dest = copy.write();
        } else {
            append(&copy, &mut dest);
        }
        assert_eq!(dest, edited);
        let [live, peak, realloc, eight, sixteen, thirtytwo] = count::stats();
        let first = [count::CALLS.load(SeqCst)-calls, count::BYTES.load(SeqCst)-bytes];
        let cap = dest.capacity();
        dest.clear();
        append(&copy, &mut dest);
        assert_eq!(dest, edited);
        assert_eq!(count::CALLS.load(SeqCst), calls + first[0]);
        let kept = if mode == "reserved" { live } else {
            drop(dest);
            count::live()
        };
        drop(copy);
        let final_live = count::live();
        count::stop();
        assert_eq!(final_live, 0);
        assert_eq!(source.write(), data);
        println!(r#"{{"library":"{library}","shared":{shared},"mode":"{mode}","clone":{cloned},"append":{mutated},"calls":{},"requested":{},"realloc":{realloc},"buckets_8_16_32":[{eight},{sixteen},{thirtytwo}],"capacity":{cap},"peak":{peak},"live":{live},"kept":{kept},"after_drop":{final_live}}}"#,first[0],first[1]);
    }
}
fn main() {
    let data = fs::read(env::args().nth(1).unwrap()).unwrap();
    let mut reference = peer::Large::decode(&*data).unwrap();
    reference.edit_values();
    let mut histogram = std::collections::BTreeMap::<usize, usize>::new();
    for record in &reference.records {
        let payload = record.counts.iter().map(|&v| prost::encoding::encoded_len_varint(v as u64)).sum();
        *histogram.entry(payload).or_default() += 1;
    }
    let expected = reference.encode_to_vec();
    println!(r#"{{"output_bytes":{},"edited_widths":{:?}}}"#,expected.len(), histogram.into_iter().map(|(a,b)| [a,b]).collect::<Vec<_>>());
    for shared in [false,true] {
        traffic::<native::Large>(&data, &expected, shared, "pbrs", |v,dest| v.encode(dest).unwrap());
        traffic::<peer::Large>(&data, &expected, shared, "prost", |v,dest| v.encode(dest).unwrap());
    }
}
