"""Instrument an isolated RX-10l tree. Run from repository root, Python 3.11+."""
from pathlib import Path
from runpy import run_path
import sys

sys.path.insert(0, "docs/evidence/rx-10l")
import prepare
tools = run_path("docs/evidence/rx-10h/prepare.py")
edit, append = tools["edit"], tools["append"]
PIN = "525860a3da24bd3d6e6dfd247827aec976c593e3"


def instrument(root):
    grpc = root / "pbrs-grpc/src"
    src = root / "rpc-bench/src"
    # Each closed-loop worker owns one call at a time. A Tokio task-local
    # follows that worker across polls on different runtime threads.
    append(grpc / "lib.rs", """
tokio::task_local! {
    #[doc(hidden)]
    pub static RX_CALL: std::cell::Cell<(u32, u64)>;
}
""")
    # Record the assigned HTTP/2 stream, including the cached POST path.
    # No extra lock, request header, user payload, or inferred call order.
    mark = "let mut stream = me.store.insert_new(stream_id, send_window, recv_window);"
    edit(grpc / "h2_backend/proto/streams/streams.rs", mark, mark + """
        let _ = crate::RX_CALL.try_with(|slot| {
            assert_eq!(slot.replace((u32::from(stream_id), 0)), (0, 0));
        });""", 3)
    main, load = src / "main.rs", src / "load.rs"
    mark = "async fn main() {"
    edit(main, mark, mark + "\n    rxmark::client_start();")
    mark = "    if let Some(samples) = &load_gen.first_responses {"
    edit(main, mark, "    rxmark::client_snapshot();\n" + mark)
    mark = """            handles.spawn(async move {
                while running.load(Ordering::Relaxed) {"""
    edit(load, mark, """            handles.spawn(pbrs_grpc::RX_CALL.scope(std::cell::Cell::new((0, 0)), async move {
                while running.load(Ordering::Relaxed) {""")
    mark = "                    let t_sched = Instant::now();"
    edit(load, mark, "                    let rx_start = rxmark::now();\n" + mark)
    mark = """                    state.record_call_outcome(t_sched, t_actual, res, timed_out, timeout, ());
                }
            });"""
    edit(load, mark, """                    let rx_end = rxmark::now();
                    state.record_call_outcome(t_sched, t_actual, res, timed_out, timeout, ());
                    let (id, first) = pbrs_grpc::RX_CALL.with(std::cell::Cell::take);
                    rxmark::client_record(id, rx_start, first, rx_end);
                }
            }));""")
    mark = "                                .map(|(samples, start)| (samples, start.elapsed()));"
    edit(src / "native_prost.rs", mark, mark + """
                            if first_latency.is_some() {
                                let first = rxmark::now();
                                pbrs_grpc::RX_CALL.with(|slot| {
                                    let (id, old) = slot.get();
                                    assert!(id > 0 && old == 0);
                                    slot.set((id, first));
                                });
                            }""")
    append(root / "rxmark/marks.rs", """
// This table is separate from the server table. In particular, observing
// DATA in the client's HTTP/2 transport does not populate a server marker.
static CLIENT: OnceLock<Vec<[AtomicU64; 4]>> = OnceLock::new();

pub fn client_start() {
    if let Ok(n) = std::env::var("RX_CLIENT_COUNT") {
        assert!(std::env::var_os("RX10_COUNT").is_none());
        let count = n.parse::<usize>().unwrap();
        assert!(count > 0);
        let rows = (0..count).map(|_| std::array::from_fn(|_| AtomicU64::new(0))).collect();
        assert!(CLIENT.set(rows).is_ok());
    }
}

pub fn client_record(id: u32, start: u64, first: u64, end: u64) {
    let Some(rows) = CLIENT.get() else { return };
    assert!(id % 2 == 1 && 0 < start && start <= first && first <= end);
    let row = &rows[id as usize / 2];
    assert_eq!(row[0].swap(u64::from(id), Relaxed), 0);
    row[1].store(start, Relaxed);
    row[2].store(first, Relaxed);
    row[3].store(end, Release);
}

pub fn client_snapshot() {
    let Some(rows) = CLIENT.get() else { return };
    let path = std::env::var_os("RX_CLIENT_TRACE").unwrap();
    let mut out = std::io::BufWriter::new(std::fs::File::create_new(path).unwrap());
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row[0].load(Relaxed), 2 * i as u64 + 1);
        for field in row {
            out.write_all(&field.load(Relaxed).to_le_bytes()).unwrap();
        }
    }
    out.flush().unwrap();
}
""")


def setup(root):
    prepare.PIN = PIN
    prepare.setup(root)
    instrument(root)


if __name__ == "__main__":
    setup(Path(sys.argv[1]).resolve())
