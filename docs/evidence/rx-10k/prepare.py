"""RX-10k. Instrument an isolated server tree with RX-10i and RX-10j observers."""
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
import sys
import tomllib

PIN = "83af17c6c29a5597b75e1623f5946dbc2ed82c1d"


def probe(name):
    spec = spec_from_file_location(name, f"docs/evidence/rx-10{name}/prepare.py")
    module = module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def setup(root):
    h, i, j = map(probe, "hij")
    edit, append = h.edit, h.append
    i.PIN = PIN
    i.setup(root, budget=False)
    bench = root / "rpc-bench/Cargo.toml"
    lock = tomllib.loads(bench.with_name("Cargo.lock").read_text())["package"]
    before = h.metadata(root, "--locked")
    entry, = (p for p in lock if p["name"] == "tokio")
    tokio = h.registry(before, root, "tokio", entry["version"], entry["checksum"])
    edit(bench, "[patch.crates-io]", '[patch.crates-io]\ntokio.path = "../' + tokio.name + '"')
    append(tokio / "Cargo.toml", '[dependencies.rxmark]\npath = "../rxmark"')
    edit(root / "rxmark/Cargo.toml", '["time"]', '["time", "thread"]')
    src = root / "pbrs-grpc/src"
    j.instrument(tokio, src)
    marks = root / "rxmark/marks.rs"
    # Same raw monotonic clock as the socket observer. Only the accepting
    # poll_closed call is attached to a dequeue, even if it returns Pending.
    edit(marks, "const N: usize = 14;", "const N: usize = 18;")
    append(marks, """
thread_local! {
    static ACCEPT: Cell<u64> = const { Cell::new(0) };
    static FLUSHED: Cell<u64> = const { Cell::new(0) };
    static THREAD: u64 = rustix::thread::gettid().as_raw_pid() as u64;
}
pub fn now() -> u64 { ns(ClockId::MonotonicRaw) }
pub fn tid() -> u64 { THREAD.with(|t| *t) }
pub fn begin() { ACCEPT.set(now()); }
pub fn returned() { FLUSHED.set(now()); }
""")
    edit(marks, "record(id, 2);", """record(id, 2);
    let r = row(id).unwrap();
    r[16].store(ACCEPT.get(), Relaxed);
    r[17].store(FLUSHED.get(), Relaxed);""")
    accept = src / "h2_backend/server.rs"
    a = "if self.poll_closed(cx)?.is_ready() {"
    b = "if let Some(inner) = self.connection.next_incoming() {"
    edit(accept, a, "rxmark::begin();\n        " + a)
    edit(accept, b, "rxmark::returned();\n        " + b)
    key = "tokio::task::coop::rx14::handler();"
    edit(src / "server/drain.rs", key, key + """
    rxmark::record(rxmark::current_rpc(), 14);
    if !tokio::task::coop::has_budget_remaining() {
        rxmark::record(rxmark::current_rpc(), 15);
    }""")
    # One small row per outer connection poll. Capture write grants on
    # the polling thread and drain them after recording its exit time.
    counters = tokio / "src/task/coop/rx14.rs"
    edit(counters, "const FIELDS: usize = 14;", """const FIELDS: usize = 17;
static WRITES: OnceLock<Mutex<Vec<u64>>> = OnceLock::new();
thread_local! {
    static CHARGES: std::cell::RefCell<Vec<u64>> = std::cell::RefCell::new(Vec::with_capacity(128));
}""")
    edit(counters, "    ROWS.set(", """    WRITES.set(Mutex::new(Vec::with_capacity(8 * count))).unwrap();
    ROWS.set(""")
    edit(counters, "r[0].set(remaining());", """r[0].set(remaining());
        r[14].set(rxmark::now());
        r[16].set(rxmark::tid());""")
    edit(counters, "r[1].set(remaining());", """r[15].set(rxmark::now());
            r[1].set(remaining());""")
    a = "ROWS.get().unwrap().lock().unwrap().push(row);"
    edit(counters, a, a + """
        CHARGES.with(|v| WRITES.get().unwrap().lock().unwrap().append(&mut v.borrow_mut()));""")
    edit(counters, "add(kind, 1);", """if kind == 3 {
        CHARGES.with(|v| v.borrow_mut().push(rxmark::now()));
    }
    add(kind, 1);""")
    edit(counters, "    for row in ROWS.get().unwrap().lock().unwrap().iter() {", """
    let rows = ROWS.get().unwrap().lock().unwrap();
    output.write_all(&(rows.len() as u64).to_le_bytes()).unwrap();
    for row in rows.iter() {""")
    edit(counters, "    output.flush().unwrap();", """    for t in WRITES.get().unwrap().lock().unwrap().iter() {
        output.write_all(&t.to_le_bytes()).unwrap();
    }
    output.flush().unwrap();""")
    main = root / "rpc-bench/src/main.rs"
    a = "rxmark::start(count.parse().unwrap());"
    edit(main, a, a + "\n        tokio::task::coop::rx14::start(count.parse().unwrap());")
    edit(main, "rxmark::snapshot();", "tokio::task::coop::rx14::snapshot();\n            rxmark::snapshot();")
    after = h.metadata(root)
    def packages(meta):
        return sorted((p["name"], p["version"]) for p in meta["packages"])
    if packages(before) != packages(after):
        raise ValueError("dependency change")
    pkg, = (p for p in after["packages"] if p["name"] == "tokio")
    if Path(pkg["manifest_path"]) != tokio / "Cargo.toml":
        raise ValueError("wrong Tokio build")


if __name__ == "__main__":
    setup(Path(sys.argv[1]).resolve())
