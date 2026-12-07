"""Build the Rust and direct Google C/upb lifecycle peers without running timings."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--repo", type=Path, required=True)
p.add_argument("--crate", type=Path, required=True)
p.add_argument("--work", type=Path, required=True)
p.add_argument("--headers", type=Path, required=True, help="Google protobuf-4.35.1-release/libupb")
p.add_argument("--archive", type=Path, required=True, help="pinned Google liblibupb.a")
p.add_argument("--target", type=Path, help="optional existing release build cache")
a = p.parse_args()
here = Path(__file__).resolve().parent
repo = a.repo.resolve()
work = a.work.resolve()
work.mkdir()
probe = work/"probe"
src = probe/"src"
src.mkdir(parents=True)
evidence = repo/"docs/evidence/kernel-upb-lifecycle-20261207"

def check(path, expected):
    actual = hashlib.sha256(path.read_bytes()).hexdigest()
    if actual != expected:
        raise ValueError(f"wrong checksum for {path}: {actual}")

native_header = a.headers/"upb/upb.h"
check(native_header,"a9fd697a9e280a180019bbf9d2ad735731896093a5a6edef00f88a3a9ce036ec")
check(a.archive,"428ee54f9a4a8dc6e666143510747b9c8e11d6dca4c9d51c4543d670c526fd7d")
if subprocess.check_output(["protoc","--version"],text=True).strip() != "libprotoc 35.1":
    raise ValueError("need official protoc 35.1")
for schema in (evidence/"resolved-fields/wide.proto", evidence/"required-validation/controls.proto"):
    subprocess.run(["protoc","-I",schema.parent,f"--rust_out={src}",
                    "--rust_opt=experimental-codegen=enabled,kernel=upb",schema.name], check=True)
schema = repo/"proto/codec_cases.proto"
wire = probe/"wire.bin"
wire.write_bytes(subprocess.check_output(["protoc","-I",schema.parent,"--encode=cases.Scalars",schema.name],
                 input=b"id:7 seq:3 ok:true status:STATUS_OK ts:1700000000 lat:1.5\n"))
check(wire, "0cf288e21b4b02780f0cb7777586e29299c064dec1ec4cd9fb10636e100c6cd6")
cases = repo/"tonic-bench/checked_v4/codec_cases.u.pb.rs"
check(cases, "e46337aa57e11739e462f56fcedcf8f0553fb7a8933356a239893a7f2c0d35af")
shutil.copy2(cases, src/"cases.rs")
shutil.copy2(here/"probe.rs", src/"main.rs")
shutil.copy2(here/"probe.lock", probe/"Cargo.lock")
(probe/"Cargo.toml").write_text(
    '[package]\nname="reuse-probe"\nversion="0.0.0"\nedition="2021"\npublish=false\n'
    '[workspace]\n[features]\nmeter=[]\n[dependencies]\n'
    'protobuf={package="pbrs",path='+json.dumps(str(a.crate.resolve()))+'}\n')
target = a.target.resolve() if a.target else work/"target"
env = dict(os.environ,CARGO_TARGET_DIR=str(target),CARGO_INCREMENTAL="0")
for name, flags in (("cpu", []), ("meter", ["--features","meter"])):
    subprocess.run(["cargo","build","--manifest-path",probe/"Cargo.toml","--release",
                    "--locked","--offline","-j1",*flags],env=env,check=True)
    shutil.copy2(target/"release/reuse-probe",work/name)
    subprocess.run([work/name,"verify"],check=True)
subprocess.run(["cc","-O3","-DNDEBUG","-std=c99","-Wall","-Wextra","-Werror",
                "-isystem",a.headers,"-isystem",a.headers/"third_party/utf8_range",
                here/"peer.c",a.archive,"-o",work/"c"],check=True)
subprocess.run([work/"c","meter","16","16",wire],check=True)
