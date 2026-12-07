"""Check the exact committed balance conversion against rational arithmetic."""
from fractions import Fraction
from hashlib import sha256
from math import floor, inf, nextafter
from pathlib import Path
import random
import struct
import subprocess
import tempfile


def bits(value):
    return struct.unpack(">Q", struct.pack(">d", value))[0]


def number(pattern):
    return struct.unpack(">d", struct.pack(">Q", pattern))[0]


def cases():
    # Input balance, old capacity and new capacity in milli-tokens.
    yield from [(24.0, 47.0, 94), (7.0, 10.0, 11000), (15.0, 22.0, 22000)]
    for cap_bits in [*range(1, 13), 99, 1 << 51, (1 << 52) - 1, 1 << 52, (1 << 52) + 1]:
        for balance_bits in sorted({0, 1, cap_bits // 2, cap_bits - 1, cap_bits}):
            for target in (1, 2, 3, 7, 94, 1000, 999999, 1000000):
                yield number(balance_bits), number(cap_bits), target

    rng = random.Random(0xA6F100)
    for _ in range(8000):
        cap_bits = rng.randint(1, bits(1000.0))
        capacity = number(cap_bits)
        target = rng.randint(1, 1000000)
        center = float(Fraction(capacity) * rng.randint(0, target) / target)
        for balance in (nextafter(center, 0), center, nextafter(center, inf)):
            if balance <= capacity:
                yield balance, capacity, target
        yield number(rng.randint(0, cap_bits)), capacity, target

    for _ in range(3000):
        capacity = rng.randint(1, 1000)
        center = float(rng.randint(0, capacity))
        target = capacity * rng.randint(1, 1000)
        for balance in (nextafter(center, 0), center, nextafter(center, inf)):
            if balance <= capacity:
                yield balance, float(capacity), target


def main():
    commit = "5a14e6159420380f1170ac9f353a29c705faaa82"
    source = subprocess.check_output(
        ["git", "show", f"{commit}:pbrs-grpc/src/service_config.rs"], text=True
    )
    start = source.index("    fn rescaled_milli_tokens(")
    end = source.index("\n    }\n", start) + len("\n    }")
    method = source[start:end]
    assert sha256(method.encode()).hexdigest() == "121a46de5d469944f6f02d510fd675aa43556412288aa2c110e59fd5cf4fa1d6"

    driver = """
use std::io::{self, BufRead};
struct TokenUnits { capacity_units: f64 }
struct TokenBalance { remaining: f64, rules: TokenUnits }
impl TokenBalance { METHOD }
fn main() {
    let mut count = 0;
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut fields = line.split_whitespace().map(|s| s.parse::<u64>().unwrap());
        let remaining = f64::from_bits(fields.next().unwrap());
        let capacity_units = f64::from_bits(fields.next().unwrap());
        let target = f64::from_bits(fields.next().unwrap());
        let expected = fields.next().unwrap();
        let bucket = TokenBalance { remaining, rules: TokenUnits { capacity_units } };
        assert_eq!(bucket.rescaled_milli_tokens(target).to_bits(), expected, "{line}");
        count += 1;
    }
    println!("{count} Rust results matched");
}
""".replace("METHOD", method)
    rows = []
    up = down = 0
    for balance, capacity, target in cases():
        expected = Fraction(balance) * target // Fraction(capacity)
        estimate = floor((balance * target) / capacity)
        up += estimate < expected
        down += estimate > expected
        rows.append(f"{bits(balance)} {bits(capacity)} {bits(target)} {bits(expected)}\n")
    assert (len(rows), up, down) == (41602, 31, 4203)
    with tempfile.TemporaryDirectory() as work:
        main_rs = Path(work) / "main.rs"
        executable = Path(work) / "rescale"
        main_rs.write_text(driver)
        subprocess.run(["rustc", "-O", main_rs, "-o", executable], check=True)
        subprocess.run([executable], input="".join(rows), text=True, check=True)
    print(f"Initial floors corrected upward {up}, downward {down}")


if __name__ == "__main__":
    main()
