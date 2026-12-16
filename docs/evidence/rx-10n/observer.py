"""Stage the private first-poll experiment in RX-10l's native server observer."""
from hashlib import sha256
from pathlib import Path
from runpy import run_path
import sys

sys.path.insert(0, "docs/evidence/rx-10l")
import prepare
edit = run_path("docs/evidence/rx-10h/prepare.py")["edit"]
PIN = "2f75b7a57c42e80085072546963e6cc5d0798a47"
CONN = Path("pbrs-grpc/src/server/connection.rs")
TRIAL = "0bddbfa5e97427aaab10e6230fbee7d7995f40b2dbd6eb57a08ae338117bcc56"


def instrument(out, trial):
    conn, marks = out / CONN, out / "rxmark/marks.rs"
    source = (trial / CONN if trial.is_dir() else trial).read_bytes()
    if sha256(source).hexdigest() != TRIAL:
        raise ValueError("unexpected trial connection.rs")
    source = source.decode()

    # Copy the wrapper and first-poll gate from the actual uninstrumented
    # trial. Keep RX-10l's PolledRpc around both the gate and the service.
    handshake = "    let handshake = R::timeout("
    edit(conn, conn.read_text().split(handshake, 1)[0], source.split(handshake, 1)[0])
    push = "                rxmark::record(rx_id, 3);"
    candidate = source.split("                let rpc_config = &config;\n", 1)[1].split(
        "                admitted.push(", 1)[0]
    edit(conn, push, candidate + """                assert!(steady);
                let enabled = rxmark::admit(rx_id, candidate.is_some());
                let candidate = if enabled { candidate } else { None };
""" + push)
    permit = "                    let _permit = permit;\n"
    gate = source.split(permit, 1)[1].split("                    if let (Some(obs), Some(queued_at))", 1)[0]
    edit(conn, permit, permit + gate)

    # Record only a successful reservation and its own next poll. A sibling
    # can own the sole slot. In that case neither timestamp should be set.
    registration = "            child.register(cx.waker());"
    edit(conn, registration, registration + """
            rxmark::assert_child(rxmark::current_rpc(), cx.waker());
            rxmark::record(rxmark::current_rpc(), 39);""")
    resume = "        .await;\n    }\n\n    fn poll_owner"
    edit(conn, resume, """        .await;
        rxmark::record(rxmark::current_rpc(), 40);
    }

    fn poll_owner""")
    marker = "let _probe = rxmark::enter(*me.id);"
    edit(conn, marker, "rxmark::before(*me.id, tokio::task::coop::has_budget_remaining());\n        " + marker)
    edit(marks, "const N: usize = 35;", "const N: usize = 41;")
    marker = "pub fn start(count: usize) {"
    edit(marks, marker, marker + """
    MODE.set(match std::env::var("RX_ADMISSION").unwrap().as_str() {
        "stock" => false,
        "yield" => true,
        _ => panic!("unknown admission policy"),
    }).unwrap();""")
    # Fields 35..38 retain RX-10m's units and mode labels. Here 'yield'
    # enables only the first-poll gate, never the older post-push yield.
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


def trace(out, trial):
    prepare.PIN = PIN
    prepare.setup(out)
    instrument(out, trial)


if __name__ == "__main__":
    trace(*[Path(v).resolve() for v in sys.argv[1:]])
