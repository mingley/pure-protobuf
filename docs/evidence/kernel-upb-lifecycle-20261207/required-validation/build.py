"""Rebuild the strict/partial parse probe against a local shipping source tree."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

here = Path(__file__).resolve().parent
p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--repo", type=Path, required=True, help="checkout containing the fixture and checked-in Google Rust bindings")
p.add_argument("--crate", type=Path, required=True, help="pbrs source crate at the measured revision")
p.add_argument("--work", type=Path, required=True, help="new directory for the probe and Cargo output")
p.add_argument("--target", type=Path, help="reuse a prepared Cargo target directory")
a = p.parse_args()
a.work = a.work.resolve()
a.work.mkdir()
probe = a.work / "probe"
src = probe / "src"
src.mkdir(parents=True)
assert subprocess.check_output(["protoc", "--version"], text=True).strip() == "libprotoc 35.1"
subprocess.run(["protoc", "-I", here, "--rust_out=" + str(src),
                "--rust_opt=experimental-codegen=enabled,kernel=upb", "controls.proto"], check=True)
schema = a.repo.resolve() / "proto/codec_cases.proto"
wire = subprocess.check_output(["protoc", "-I", schema.parent, "--encode=cases.Scalars", schema.name],
                              input=b"id:7 seq:3 ok:true status:STATUS_OK ts:1700000000 lat:1.5\n")
assert hashlib.sha256(wire).hexdigest() == "0cf288e21b4b02780f0cb7777586e29299c064dec1ec4cd9fb10636e100c6cd6"
(probe / "wire.bin").write_bytes(wire)
cases = a.repo / "tonic-bench/checked_v4/codec_cases.u.pb.rs"
assert hashlib.sha256(cases.read_bytes()).hexdigest() == "e46337aa57e11739e462f56fcedcf8f0553fb7a8933356a239893a7f2c0d35af"
shutil.copy2(cases, src / "cases.rs")
shutil.copy2(here / "probe.rs", src / "main.rs")
shutil.copy2(here / "probe.lock", probe / "Cargo.lock")
(probe / "Cargo.toml").write_text(
    '[package]\nname="strict-walk"\nversion="0.0.0"\nedition="2021"\npublish=false\n'
    '[workspace]\n[features]\nmeter=[]\n[dependencies]\n'
    'protobuf={package="pbrs",path=' + json.dumps(str(a.crate.resolve())) + '}\n'
)
target = a.target.resolve() if a.target else a.work / "target"
env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_INCREMENTAL="0")
for name, flags in (("cpu", []),("meter", ["--features","meter"])):
    subprocess.run(["cargo", "build", "--manifest-path", probe / "Cargo.toml", "--release",
                    "--locked", "--offline", "-j1", *flags], env=env, check=True)
    dest = a.work / name
    shutil.copy2(target / "release/strict-walk", dest)
    subprocess.run([dest, "verify"], check=True)
