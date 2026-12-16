// Alternate main for probe.rs. Time a batch of size calls per clock read.
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let data = std::fs::read(&args[1]).unwrap();
    let value = Batch::parse(&data).unwrap();
    assert_eq!(value.serialized_len(), data.len());
    assert_eq!(value.serialize().unwrap(), data);
    let blocks: usize = args[2].parse().unwrap();
    let count: usize = args[3].parse().unwrap();
    let mut samples = Vec::with_capacity(blocks);
    let mut sum = 0;
    for _ in 0..65536 {
        black_box(record_window(&value, false));
    }
    let start = cpu_ns();
    for _ in 0..blocks {
        let t = std::time::Instant::now();
        for _ in 0..count {
            sum += record_window(&value, false);
        }
        samples.push(t.elapsed().as_nanos());
    }
    let cpu = cpu_ns() - start;
    assert_eq!(sum, blocks * count * data.len());
    samples.sort_unstable();
    println!(
        "{cpu} {} {}",
        samples[(blocks - 1) / 2],
        samples[(99 * blocks).div_ceil(100) - 1]
    );
}
