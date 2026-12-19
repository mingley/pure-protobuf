use pbrs::rt::{PackedCodec, VarintU32};

fn main() {
    for mut ids in [
        vec![u32::MAX, u32::MAX, 1 << 21, 1, 1],
        vec![1; 17],
        vec![127; 24],
        vec![128; 9],
        vec![1 << 14; 10],
    ] {
        let mut wire = Vec::new();
        VarintU32::encode(&ids, &mut wire);
        let mut decoded = Vec::new();
        VarintU32::decode(&wire, &mut decoded).unwrap();
        assert_eq!(ids, decoded);
        print!(
            "{} bytes, {} ids starting at {} | {}",
            wire.len(),
            ids.len(),
            ids[0],
            decoded.capacity()
        );
        for _ in 0..4 {
            ids.push(5);
            decoded.push(5);
            assert_eq!(ids, decoded);
            print!(" {}", decoded.capacity());
        }
        println!();
    }
}
