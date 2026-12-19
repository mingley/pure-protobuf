//! Idle dispatcher control. No runtime, allocation, user task or socket in the loop.
use std::time::Instant;

fn main() {
    let rate: u64 = std::env::args().nth(1).unwrap().parse().unwrap();
    assert!(matches!(rate, 6500 | 17000 | 25000));
    let period = (1_000_000_000 + rate / 2) / rate;
    let offers = 2_000_000_000u64.div_ceil(period);
    let mut max_lag = 0;
    let mut late = 0;
    let start = Instant::now();
    for n in 0..offers {
        let scheduled = n * period;
        let lag = loop {
            let now = start.elapsed().as_nanos() as u64;
            if now >= scheduled {
                break now - scheduled;
            }
            std::hint::spin_loop();
        };
        late += u64::from(lag >= period);
        max_lag = max_lag.max(lag);
    }
    println!("{offers} {late} {max_lag}");
}
