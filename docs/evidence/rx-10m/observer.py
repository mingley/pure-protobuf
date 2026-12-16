"""Apply the trial inside the private RX-10l observer. Source checkout stays clean."""
from pathlib import Path
from runpy import run_path
import sys

sys.path.insert(0, "docs/evidence/rx-10l")
import prepare
edit = run_path("docs/evidence/rx-10h/prepare.py")["edit"]
PIN = "6892ee61ae4128dfc67a209dfc7bb79742f556ce"


def trace(out, trial):
    prepare.PIN = PIN
    prepare.setup(out)
    path = Path("pbrs-grpc/src/server/connection.rs")
    conn, marks = out / path, out / "rxmark/marks.rs"
    # Use the same helper as the uninstrumented trial. In the observer only,
    # record whether the shared budget was empty even for the stock policy.
    helper = (trial / path).read_text().split("async fn yield_depleted_admission()", 1)[1]
    helper = "async fn yield_depleted_admission()" + helper.split("/// Poll newly admitted", 1)[0]
    marker = "/// Poll newly admitted"
    edit(conn, marker, helper + marker)
    tail = "super::deadline::serve::<R, _>(dispatch, rpc).await;\n                }});"
    edit(conn, tail, tail + """
                assert!(steady);
                if rxmark::admit(rx_id, tokio::task::coop::has_budget_remaining()) {
                    yield_depleted_admission().await;
                }""")
    marker = "let _probe = rxmark::enter(*me.id);"
    edit(conn, marker, "rxmark::before(*me.id, tokio::task::coop::has_budget_remaining());\n        " + marker)
    edit(marks, "const N: usize = 35;", "const N: usize = 39;")
    marker = "pub fn start(count: usize) {"
    edit(marks, marker, marker + """
    MODE.set(match std::env::var("RX_ADMISSION").unwrap().as_str() {
        "stock" => false,
        "yield" => true,
        _ => panic!("unknown admission policy"),
    }).unwrap();""")
    with marks.open("a") as f:
        f.write("""
static MODE: OnceLock<bool> = OnceLock::new();

pub fn admit(id: u32, has_budget: bool) -> bool {
    let r = row(id).unwrap();
    let enabled = *MODE.get().unwrap();
    assert_eq!(r[35].swap(1 + u64::from(has_budget), Relaxed), 0);
    r[38].store(1 + u64::from(enabled), Release);
    enabled
}

pub fn before(id: u32, has_budget: bool) {
    let r = row(id).unwrap();
    let level = 1 + u64::from(has_budget);
    if r[POLLS].load(Relaxed) == 0 {
        r[36].store(level, Relaxed);
    }
    if r[14].load(Relaxed) == 0 {
        r[37].store(level, Release);
    }
}
""")


if __name__ == "__main__":
    trace(*[Path(v).resolve() for v in sys.argv[1:]])
