"""Build a second generated consumer from the SX driver to sample live heap requests."""
from pathlib import Path
import os, subprocess
root = Path(os.environ["CARGO_TARGET_DIR"])
app = root / "large-probe"
source = (app/"src/main.rs").read_text()
text = source[:source.index("fn main() {")]
text = text.replace("pub struct Alloc;", """pub struct Alloc;
    static PEAK: AtomicU64 = AtomicU64::new(0);
    static GROW: AtomicU64 = AtomicU64::new(0);
    static BUCKET: [AtomicU64; 3] = [const {AtomicU64::new(0)}; 3];
    pub fn live() -> u64 {
        BYTES.load(Ordering::SeqCst).checked_sub(FREED.load(Ordering::SeqCst)).unwrap()
    }
    pub fn mark() {
        PEAK.store(live(), Ordering::SeqCst);
        GROW.store(0, Ordering::SeqCst);
        for value in &BUCKET { value.store(0, Ordering::SeqCst); }
    }
    pub fn stats() -> [u64; 6] {
        [live(), PEAK.load(Ordering::SeqCst), GROW.load(Ordering::SeqCst),
        BUCKET[0].load(Ordering::SeqCst), BUCKET[1].load(Ordering::SeqCst),
        BUCKET[2].load(Ordering::SeqCst)]
    }
    fn observe(size: usize) {
        PEAK.fetch_max(live(), Ordering::SeqCst);
        if let Some(i) = [8, 16, 32].iter().position(|&v| v == size) {
            BUCKET[i].fetch_add(1, Ordering::SeqCst);
        }
    }""")
text = text.replace("BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);",
                    "BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed); observe(layout.size());")
text = text.replace("FREED.fetch_add(old.size() as u64, Ordering::Relaxed);",
                    "FREED.fetch_add(old.size() as u64, Ordering::Relaxed); GROW.fetch_add(1, Ordering::SeqCst); observe(new);")
text = text.replace("ENABLED.store(true,", "mark(); ENABLED.store(true,")
path = app/"src/bin/traffic.rs"
path.parent.mkdir(exist_ok=True)
path.write_text("#![allow(dead_code, unused_imports)]\n" + text + Path(__file__).with_suffix(".rs").read_text())
try:
    subprocess.run(["cargo", "run", "--locked", "--release", "--manifest-path", app/"Cargo.toml",
                    "--features", "stock,allocations", "--bin", "traffic", "--",
                    Path(os.environ["SX_GRPC_DIR"])/"codec/data/large.pb"],check=True)
finally:
    path.unlink()
