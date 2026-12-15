// Measure the existing signed path using the same sampling helper.
fn main() {
    use pbrs::rt::{Bytes, PackedI32, Wire};
    let mut payload = vec![0, 1, 128, 1, 4];
    payload.extend([0xff; 9]);
    payload.push(1); // Canonical sign extension of -1.
    let backing = Bytes::copy_from_slice(&payload);
    let args: Vec<_> = env::args().collect();
    let prepare = |shared: bool| {
        let mut f = PackedI32::new();
        if shared {
            f.append_wire(Wire::from_bytes(backing.clone())).unwrap();
        } else {
            f.append_bytes(&payload).unwrap();
        }
        f
    };
    if args[2] == "check" {
        for shared in [false, true] {
            let f = prepare(shared);
            assert_eq!(f.packed_bytes().unwrap(), payload);
            assert_eq!(f.packed_bytes().unwrap(), payload);
            assert!(f.iter().copied().eq([0, 1, 128, 4, -1]));
        }
        return;
    }
    let shared = args[3].starts_with("shared-");
    let warm = args[3].ends_with("again");
    sample(
        args[4].parse().unwrap(),
        1,
        || {
            let f = prepare(shared);
            if warm {
                black_box(f.packed_bytes().unwrap());
            }
            f
        },
        |f| {
            black_box(f.packed_bytes().unwrap());
        },
    );
}
