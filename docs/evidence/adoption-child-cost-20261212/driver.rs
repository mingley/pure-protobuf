// Appended to the locked proof consumer's allocator counters and process clock.
use pbrs_adoption_corpus::workloads::CodecCase;
use std::hint::black_box;

fn main() {
    let mut args = std::env::args().skip(1);
    let id = args.next().unwrap();
    let n = args.next().unwrap().parse::<u64>().unwrap();
    assert!(n > 0 && args.next().is_none());
    let case = CodecCase::prepare(&id);
    let q = case.qualification();
    assert_eq!(q["fresh_decode_clone_full_equality"], "passed");
    assert_eq!(q["complete_reads"], "passed");
    let checksum = q["read_checksum"].as_u64().unwrap();
    let expected = match q["operation"].as_str().unwrap() {
        "OwnedDecode" => 1,
        "ReadAll" => checksum,
        _ => panic!("expected an owned decode or full read"),
    };
    for _ in 0..32 {
        assert_eq!(black_box(case.work()), expected);
    }
    let mut sum = 0u64;
    let start = cpu_ns();
    let wall = std::time::Instant::now();
    #[cfg(feature = "allocations")]
    count::start();
    for _ in 0..n {
        sum = sum.wrapping_add(black_box(case.work()));
    }
    #[cfg(feature = "allocations")]
    let (calls, bytes) = count::stop();
    let elapsed = wall.elapsed().as_nanos();
    let cpu = cpu_ns() - start;
    assert_eq!(sum, expected.wrapping_mul(n));
    print!(
        "{},{},{checksum},{sum},",
        q["wire_bytes"],
        q["wire_fingerprint"].as_str().unwrap()
    );
    #[cfg(feature = "allocations")]
    {
        black_box((cpu, elapsed));
        println!(",,{calls},{bytes}");
    }
    #[cfg(not(feature = "allocations"))]
    println!("{cpu},{elapsed},,");
}
