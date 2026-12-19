"""Exercise missing, duplicate and relocated hosts with real protoc output."""
import argparse
import json
import os
from pathlib import Path
import shutil
from subprocess import PIPE, run
from tempfile import TemporaryDirectory


def command(*args, **kwargs):
    return run(args, check=True, text=True, stdout=PIPE, **kwargs).stdout.strip()


def build(root):
    # Cargo can reuse older sibling-worktree artifacts at the same target path.
    env = dict(os.environ, CARGO_TARGET_DIR=str(root / "target"))
    messages = command("cargo", "build", "--locked", "-p", "pbrs", "--lib", "--no-default-features",
                       "--features", "codegen", "--message-format=json-render-diagnostics", env=env)
    libs = [Path(path) for m in map(json.loads, messages.splitlines())
            if m["reason"] == "compiler-artifact" for path in m["filenames"]
            if path.endswith((".rlib", ".so", ".dylib", ".dll"))]
    lib, = (p for p in libs if p.name.startswith("libpbrs") and p.suffix == ".rlib")
    source = root / "prepare.rs"
    source.write_text("""
fn main() {
    let mut args = std::env::args_os().skip(1);
    let dir = args.next().unwrap();
    let bytes = std::fs::read(args.next().unwrap()).unwrap();
    let pool = pbrs::DescriptorPool::from_file_descriptor_set(&bytes).unwrap();
    println!("{:?}", pbrs::codegen::prepare_rust_out_with_extensions(dir, &pool));
}
""")
    command("rustc", "--edition=2024", "--extern", f"pbrs={lib}",
            *sorted({f"-Ldependency={p.parent}" for p in libs}),
            source, "-o", root / "prepare")


def generate(root):
    for kind in ("bytes", "string"):
        (root / kind).mkdir()
        (root / "model.proto").write_text(
            'edition = "2023"; package group_alias; '
            'message Outer { message Child { Outer parent = 1; extensions 100 to 200; } Child child = 1; } '
            'extend Outer.Child { ' + kind + ' value = 103; }')
        command("protoc", "-I.", f"--rust_out={kind}", "--rust_opt=experimental-codegen=enabled,kernel=upb",
                f"--descriptor_set_out={kind}.fds", "model.proto", cwd=root)
    (root / "missing.proto").write_text(
        'edition = "2023"; package group_alias; message Missing { extensions 100 to 200; } '
        'extend Missing { string absent = 101; }')
    command("protoc", "-I.", "--descriptor_set_out=missing.fds", "model.proto", "missing.proto", cwd=root)


def contents(case):
    return {f: f.read_bytes() for f in case.rglob("*.rs")}


def verify(root, baseline):
    for test in ("duplicate", "missing", "relocated"):
        case = root / test
        dest = case / "modules" / "deep"
        shutil.copytree(root / "string", dest)
        if test == "duplicate":
            shutil.copytree(root / "bytes", case / "legacy")
        if test == "relocated":
            (dest / "model.u.pb.rs").rename(dest / "moved.u.pb.rs")
        prepare = (root / "prepare", case, root / ("missing.fds" if test == "missing" else "string.fds"))
        before = contents(case)
        result = command(*prepare)
        after = contents(case)
        edited = [str(f.relative_to(case)) for f in before if before[f] != after[f]]
        print(test, result, "changed", edited)
        if test == "relocated":
            assert result == "Ok(())" and before != after
            assert command(*prepare) == "Ok(())" and after == contents(case)
            assert sum(b"build_mini_table_with_extensions(&[103]" in data for data in after.values()) == 1
        elif baseline:
            assert result.startswith("Ok" if test == "duplicate" else "Err")
            assert len(edited) == (2 if test == "duplicate" else 1)
        else:
            assert result.startswith("Err") and after == before


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", action="store_true", help="expect the two failures at 81f6bf09")
    args = parser.parse_args()
    print(command("git", "rev-parse", "HEAD"), command("protoc", "--version"))
    with TemporaryDirectory() as scratch:
        work = Path(scratch)
        generate(work)
        build(work)
        verify(work, args.baseline)
