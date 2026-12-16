// Alternate main for probe.rs. Re-encode the same parsed message into a fresh Vec.
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let data = std::fs::read(&args[1]).unwrap();
    let count: usize = args[2].parse().unwrap();
    let value = Batch::parse(&data).unwrap();
    assert_eq!(value.serialize().unwrap(), data);
    assert_eq!(record_window(&value, true), data.len());
    if count == 0 {
        return;
    }
    for _ in 0..8192 {
        record_window(&value, true);
    }
    let start = cpu_ns();
    let mut digest = 0;
    for _ in 0..count {
        digest += record_window(&value, true);
    }
    let elapsed = cpu_ns() - start;
    assert_eq!(digest, count * data.len());
    println!("{elapsed} {digest}");
}
