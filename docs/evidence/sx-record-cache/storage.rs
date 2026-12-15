// Append in a disposable checkout to inspect private storage after the edit.
#[test]
fn report_edited_uint32_storage() {
    use crate::rt::Bytes;
    use std::mem::{size_of, size_of_val};

    let sx = std::fs::read_to_string(std::env::var("LARGE_TEXT").unwrap()).unwrap();
    let counts = sx
        .split("records {")
        .skip(1)
        .map(|s| {
            s.lines()
                .filter_map(|line| line.strip_prefix("  counts: "))
                .map(|v| v.parse::<u32>().unwrap())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(counts.len(), 1000);
    let mut cases = vec![
        ("empty".to_string(), vec![vec![]]),
        ("one".to_string(), vec![counts[0].clone()]),
        ("many".to_string(), counts),
        (
            "long".to_string(),
            vec![[0, 128, 16384, 1 << 21, u32::MAX].repeat(512)],
        ),
    ];
    for n in 14..=18 {
        cases.push((n.to_string(), vec![vec![1; n - 1]]));
    }
    println!("shape,shared,field,boxed,values,encoded,wire_bytes");
    for (name, records) in cases {
        for shared in [false, true] {
            let mut fields = Vec::new();
            let (mut boxes, mut values, mut encoded, mut bytes) = (0, 0, 0, 0);
            for row in &records {
                let mut data = Vec::new();
                VarintU32::encode(row, &mut data);
                let mut field = PackedU32::new();
                if shared {
                    field
                        .append_wire(Wire::from_bytes(Bytes::from(data)))
                        .unwrap();
                } else {
                    field.append_bytes(&data).unwrap();
                }
                if !row.is_empty() {
                    assert_eq!(field.as_slice(), row);
                    field.push(99);
                    bytes += field.packed_bytes().unwrap().len();
                    let inner = field.inner.as_deref().unwrap();
                    assert!(inner.wire.is_none());
                    boxes += size_of_val(inner);
                    values += inner.decoded.get().unwrap().capacity() * size_of::<u32>();
                    encoded += inner.encoded.get().unwrap().capacity();
                } else {
                    assert!(field.packed_bytes().is_none() && field.inner.is_none());
                }
                fields.push(field);
            }
            let stack = fields.len() * size_of::<PackedU32>();
            println!("{name},{shared},{stack},{boxes},{values},{encoded},{bytes}");
            std::hint::black_box(&fields);
        }
    }
}
