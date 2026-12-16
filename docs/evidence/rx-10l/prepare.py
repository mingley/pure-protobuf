"""Private native server build for the RX-10l wake trace, run from the repo root."""
from pathlib import Path
from importlib.util import module_from_spec, spec_from_file_location
import sys
import tomllib

import deferred
import ready

PIN = "0196d06463d1758445f9183fd6505edc5edfe708"


def setup(root):
    spec = spec_from_file_location("previous", "docs/evidence/rx-10k/prepare.py")
    k = module_from_spec(spec)
    spec.loader.exec_module(k)
    k.PIN = PIN
    k.setup(root)
    h = k.probe("h")
    edit, append = h.edit, h.append
    manifest = root / "rpc-bench/Cargo.toml"
    before = h.metadata(root, "--locked")
    lock = tomllib.loads(manifest.with_name("Cargo.lock").read_text())["package"]
    entry, = (p for p in lock if p["name"] == "futures-util")
    fut = h.registry(before, root, entry["name"], entry["version"], entry["checksum"])
    edit(manifest, "[patch.crates-io]", '[patch.crates-io]\nfutures-util.path = "../' + fut.name + '"')
    append(fut / "Cargo.toml", '[dependencies.rxmark]\npath = "../rxmark"')
    tokio, = root.glob("tokio-1.*")
    src = root / "pbrs-grpc/src/server"
    marks = root / "rxmark/marks.rs"
    edit(marks, "const N: usize = 18;", "const N: usize = 35;")
    append(marks, """
thread_local! {
    static CHILD: Cell<Option<(*const (), *const std::task::RawWakerVTable)>> =
        const { Cell::new(None) };
}

pub fn child(id: u32, w: &std::task::Waker) {
    if START.get().is_some() {
        assert_eq!(current_rpc(), id);
        assert!(CHILD.replace(Some((w.data(), w.vtable()))).is_none());
    }
}

pub fn assert_child(id: u32, w: &std::task::Waker) {
    assert_eq!(current_rpc(), id);
    assert_eq!(CHILD.get(), Some((w.data(), w.vtable() as *const _)));
}

// The child queue's AtomicWaker can already have been taken. A parent
// callback is attributed only inside the exact deferred child's wake.
pub fn parent(polling: bool) {
    let id = deferred_rpc();
    if id != 0 {
        record(id, 30);
        row(id).unwrap()[34].store(if polling { 2 } else { 1 }, Release);
    }
}
""")
    edit(src / "connection.rs", "let _probe = rxmark::enter(*me.id);",
         "let _probe = rxmark::enter(*me.id);\n        rxmark::child(*me.id, cx.waker());")
    mark = "tokio::task::coop::rx14::wake(before & POLLING != 0);"
    edit(src / "coalesced.rs", mark, mark + "\n        rxmark::parent(before & POLLING != 0);")
    # Work may have waited for request DATA before budget exhaustion.
    # Measure the poll containing the exhausted select, not necessarily poll one.
    mark = "fields[POLLS].store(count + 1, Relaxed);"
    edit(marks, mark, """if fields[32].load(Relaxed) != 0 && fields[33].load(Relaxed) == 0 {
        fields[33].store(wall, Release);
    }
    """ + mark)
    mark = "assert_eq!(stream, id);"
    edit(marks, mark, mark + "\n    CHILD.set(None);")
    mark = "fields[SUBMITTED].store(wall_end, Release);"
    edit(marks, mark, mark + """
    } else if fields[15].load(Relaxed) != 0 && fields[32].load(Relaxed) == 0 {
        fields[32].store(wall_end, Release);""")
    deferred.instrument(tokio, edit, append)
    ready.instrument(fut, edit, append)
    after = h.metadata(root)
    def packages(meta):
        return sorted((p["name"], p["version"]) for p in meta["packages"])
    if packages(before) != packages(after):
        raise ValueError("dependency change")
    for name, folder in [("tokio", tokio), ("futures-util", fut)]:
        pkg, = (p for p in after["packages"] if p["name"] == name)
        if Path(pkg["manifest_path"]) != folder / "Cargo.toml":
            raise ValueError("wrong " + name + " build")


if __name__ == "__main__":
    setup(Path(sys.argv[1]).resolve())
