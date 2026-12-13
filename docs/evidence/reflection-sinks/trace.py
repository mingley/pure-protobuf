"""Record logical writes and copies on isolated untimed consumer sources."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tomllib

label = sys.argv[1]
original = Path("probe")
work = Path("trace-" + label)
shutil.copytree(original, work)


def cargo(*args):
    return subprocess.check_output(["cargo", *args, "--offline", "--manifest-path",
                                    str(work / "Cargo.toml")])


def add_before(file, target, code):
    s = file.read_text()
    assert s.count(target) == 1, target
    file.write_text(s.replace(target, code + "\n" + target))


metadata = json.loads(cargo("metadata", "--format-version=1", "--locked"))
package, = [p for p in metadata["packages"] if p["name"] == "bytes"]
assert package["version"] == "1.12.1"
# Patch only a local copy. Both measured executables use the unmodified crate.
dep = Path("trace-bytes")
if not dep.exists():
    shutil.copytree(Path(package["manifest_path"]).parent, dep)
    file = dep / "src/buf/buf_mut.rs"
    # put_u8 delegates to put_slice. Count it as a subset of the slice calls.
    add_before(file, "        let src = [n];", '        std::eprintln!("U 1");')
    add_before(file, "        self[..src.len()].copy_from_slice(src);",
               '        std::eprintln!("S {}\\nC {}", src.len(), src.len());')
    add_before(file, "        while !src.is_empty() {", '        std::eprintln!("S {}", src.len());')
    add_before(file, "            dst[..cnt].copy_from_slice(&src[..cnt]);",
               '            std::eprintln!("C {}", cnt);')
with (work / "Cargo.toml").open("a") as manifest:
    manifest.write('\n[patch.crates-io]\nbytes = { path = "../trace-bytes" }\n')
if label == "trial":
    add_before(work / "pbrs-0.2.4/src/dynamic.rs",
               "out.extend_from_slice(block.as_flattened());",
               'std::eprintln!("B {}", block.as_flattened().len());')
cargo("build", "--release")
lock = tomllib.loads((original / "Cargo.lock").read_text())
pkg, = [p for p in lock["package"] if p["name"] == "bytes"]
del pkg["source"], pkg["checksum"]
assert lock == tomllib.loads((work / "Cargo.lock").read_text())
for side in (["native", "peer"] if label == "base" else ["native"]):
    binary = Path(metadata["target_directory"]) / "release/reflection-screen"
    log = subprocess.run([binary, side, "trace"], capture_output=True, text=True, check=True)
    rows = {}
    counts = None
    for line in log.stderr.splitlines():
        if line.startswith("BEGIN "):
            _, key, size = line.split()
            assert counts is None and key not in rows
            counts = {"U": [], "S": [], "C": [], "B": []}
        elif line == "END":
            assert sum(counts["S"]) == sum(counts["C"]) == int(size)
            assert len(counts["C"]) == len(counts["S"]) + key.endswith("chain")
            rows[key] = [len(counts["U"]), len(counts["S"]), len(counts["C"]),
                         sum(counts["C"]), sum(counts["B"])]
            counts = None
        elif counts is not None:
            tag, n = line.split()
            counts[tag].append(int(n))
    assert len(rows) == 16 and counts is None
    name = "peer" if side == "peer" else label
    Path(f"{name}-writes.json").write_text(json.dumps(rows) + "\n")
