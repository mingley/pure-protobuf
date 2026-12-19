"""Repeat first edit with a nonempty field against C upb FASTTABLE."""
import csv
import hashlib
import os
from pathlib import Path
import random
import runpy
import subprocess
import sys


def build(out, peers, protobuf, arm):
    out.mkdir(exist_ok=True)
    src = Path("bench/kernel")
    engine = Path.cwd()
    # Only the input of the timed mutation changes. Use the existing
    # generated Rust and C tables, allocator and timing modules unchanged.
    if arm == "base":
        manifest = (src / "Cargo.toml").read_text().replace('path = "../.."', f'path = "{engine}"')
        (out / "Cargo.toml").write_text(manifest)
        for name in ["timing.rs", "count.rs", "Cargo.lock", "records.rs"]:
            (out / name).write_bytes((src / name).read_bytes())
        (out / "tests").mkdir(exist_ok=True)
        (out / "tests/verified.rs").write_bytes((src / "tests/verified.rs").read_bytes())
        driver = (src / "driver.rs").read_text()
        driver = driver.replace('fn clear_first(msg: &mut Batch) {\n    msg.values_mut().set(0, b"");', '''
fn replace_first(msg: &mut Batch, bytes: &'static [u8]) {
    msg.values_mut().set(0, bytes);''')
        driver = driver.replace("    let args: Vec<_>", '''    static VALUE: [u8; 128] = [b'x'; 128];
    let n = std::env::var("REPLACEMENT").unwrap().parse::<usize>().unwrap();
    let replacement = &VALUE[..n];
    let args: Vec<_>''')
        for msg in ("msg", "check"):
            driver = driver.replace(f"clear_first(&mut {msg});", f"replace_first(&mut {msg}, replacement);")
        assert driver.count("replace_first(") == 3
        (out / "driver.rs").write_text(driver)
        c = (src / "peer.c").read_text().replace(
            "static void clear_first(upb_Message* msg) {", """static char value[128];
static size_t size;
static void replace_first(upb_Message* msg, upb_Arena* arena) {
  const char* bytes = value;
#ifdef COPY_INTO_ARENA
  if (size) {
    char* copy = upb_Arena_Malloc(arena, size);
    if (!copy) abort();
    memcpy(copy, value, size);
    bytes = copy;
  }
#endif""")
        c = c.replace('{"", 0}', '{bytes, size}').replace("clear_first(msg);", "replace_first(msg, arena);")
        c = c.replace("clear_first(check);", "replace_first(check, owner);")
        c = c.replace("  if (argc < 5", '''  size = strtoul(getenv("REPLACEMENT"), NULL, 10);
  if (size > sizeof(value)) abort();
  memset(value, 'x', sizeof(value));
  if (argc < 5''')
        assert c.count("replace_first(") == 3 and "{bytes, size}" in c
        (out / "peer.c").write_text(c)
        for role in ["static", "copy"]:
            for suffix in ("", "-alloc"):
                flags = (["-DCOPY_INTO_ARENA"] if role == "copy" else []) + (["-DCOUNT"] if suffix else [])
                subprocess.run(["gcc", "-O3", "-DNDEBUG", "-DUPB_ENABLE_FASTTABLE", *flags,
                                "-I", protobuf, "-I", protobuf / "upb/reflection/cmake",
                                "-I", protobuf / "third_party/utf8_range", out / "peer.c",
                                peers / "fast/libfast.a", "-lm", "-o", out / (role + suffix)], check=True)
        (out / "table").write_bytes((peers / "table").read_bytes())
    env = dict(os.environ, BATCH_RS=str(peers / "adjusted-current/generated.rs"))
    for suffix in ("", "-alloc"):
        extra = ["--features", "count"] if suffix else []
        subprocess.run(["cargo", "build", "--locked", "--release", "--manifest-path", out / "Cargo.toml",
                        "--bin", "kernel-bench", *extra], env=env, check=True)
        target = Path(env["CARGO_TARGET_DIR"]) / "release/kernel-bench"
        binary = out / (arm + suffix)
        binary.write_bytes(target.read_bytes())
        binary.chmod(0o700)


def capture(out):
    driver = runpy.run_path("bench/kernel/compare.py")
    os.chdir(out)
    roles = ["base", "current", "drop-test", "static", "copy"]
    rng = random.Random(3223)
    with open("binaries.sha256", "x") as hashes:
        for role in roles:
            for suffix in ("", "-alloc"):
                name = role + suffix
                print(hashlib.sha256(Path(name).read_bytes()).hexdigest(), name, sep="  ", file=hashes)
    with open("raw.csv", "x") as raw, open("alloc.csv", "x") as counts:
        samples = csv.writer(raw, lineterminator="\n")
        alloc = csv.writer(counts, lineterminator="\n")
        samples.writerow(["case", "operation", "block", "order", "role", "batch",
                          "cpu_ns", "batch_p50_ns", "batch_p99_ns"])
        alloc.writerow(["case", "operation", "role", "batch", "calls", "requested_bytes"])
        for case in driver["cases"]():
            name, values, *_ = case
            if name not in {"unique1", "unique8", "unique1024", "varied1024"}:
                continue
            n, checksum = driver["prepare"](*case)
            offset = len(driver["field"](10, values[0]))
            tail = Path(name + ".canonical").read_bytes()[offset:]
            for size in (0, 1, 8, 128):
                os.environ["REPLACEMENT"] = str(size)
                label = f"edit-{size}"
                edited = name + "." + label
                Path(edited).write_bytes(driver["field"](10, b"x" * size) + tail)
                args = ["parse_edit", name, name + ".canonical", str(n), str(checksum), edited]
                for role in roles:
                    counts = driver["run_binary"]("./" + role + "-alloc", args)
                    alloc.writerow([name, label, role, n, *map(int, counts.split())])
                for block, order in enumerate(driver["orders"](roles, rng)):
                    for role in order:
                        result = driver["run_binary"]("./" + role, args)
                        samples.writerow([name, label, block, "/".join(order), role, n, *map(int, result.split())])


if __name__ == "__main__":
    _, command, output, *args = sys.argv
    root = Path(output).resolve()
    if command == "build":
        build(root, Path(args[0]).resolve(strict=True), Path(args[1]).resolve(strict=True), args[2])
    elif command == "capture":
        capture(root)
    else:
        raise ValueError(command)
