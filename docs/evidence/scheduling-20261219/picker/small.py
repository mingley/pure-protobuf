"""Constrain small mixed loads without changing the original snapshots or pickers."""
from hashlib import sha256
from pathlib import Path
root = Path(__file__).resolve().parent
source = (root / "final.rs").read_text()
assert sha256(source.encode()).hexdigest() == "7eb7399361bcda3623fda9181e10862782370d6149532a7aefc4567808613dc9"
start = source.index("    for &n in WIDTHS {", source.index("fn main()"))
end = source.index('    println!("width,shape,', start)
small = source[:start] + '''    for n in [2, 3] {
        for (shape, loads) in [
            ("mixed_fixed", [(2, 4), (5, 4), (2, 4)]),
            ("mixed_lower", [(1, 1), (2, 4), (2, 4)]),
        ] {
            let pool = ChannelInner::pool(n, n);
            for (load, (count, limit)) in pool.loads.iter().zip(loads) {
                set(load, count, limit);
            }
            for seed in 0..n { verify(&pool, seed); }
            rows.push((n, shape, pool));
        }
    }
''' + source[end:]
assert small[:start] == source[:start]
for role in ["before", "candidate"]:
    body = (root / f"{role}.txt").read_text()
    assert small.count(body.replace("pub(crate) fn pick(", f"fn pick_{role}(")) == 1
    print(role, sha256(body.encode()).hexdigest())
(root / "small.rs").write_text(small)
