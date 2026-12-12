// Exercise the generated size and write methods separately after each edit.
fn phases<M>(
    mut create: impl FnMut() -> M,
    outputs: &[Vec<u8>; 2],
    rounds: u32,
    mut edit: impl FnMut(&mut M, u32),
    size: impl Fn(&M) -> usize,
    write: impl Fn(&M, &mut Vec<u8>),
) {
    const N: usize = 64;
    let mut inputs: Vec<_> = (0..N).map(|_| create()).collect();
    let mut buffers: Vec<_> = (0..N).map(|_| vec![0x55; outputs[0].len()]).collect();
    let mut lengths = [0usize; N];
    let mut sizes = Totals::default();
    let mut writes = Totals::default();
    for batch in 0..=rounds {
        let first = (batch % 2) as usize;
        for (m, buf) in inputs.iter_mut().zip(&mut buffers) {
            buf.clear();
            edit(m, black_box(first as u32));
        }
        sizes.write(|| {
            for (m, len) in inputs.iter().zip(&mut lengths) {
                *len = size(black_box(m));
            }
        });
        writes.write(|| {
            for (m, buf) in inputs.iter().zip(&mut buffers) {
                write(black_box(m), buf);
            }
        });
        for (&len, buf) in lengths.iter().zip(&buffers) {
            assert_eq!(len, outputs[first].len());
            assert_eq!(buf, &outputs[first]);
        }
        if batch == 0 {
            sizes = Totals::default();
            writes = Totals::default();
        }
    }
    for t in [sizes, writes] {
        println!("{},{},{},{}", t.cpu, t.wall, t.calls, t.bytes);
    }
}
