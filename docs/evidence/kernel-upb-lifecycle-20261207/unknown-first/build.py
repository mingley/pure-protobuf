"""Rebuild the strict public unknown-field probe from the pinned repository."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

here = Path(__file__).resolve().parent
p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--repo", required=True, type=Path)
p.add_argument("--work", required=True, type=Path, help="new directory for source and standalone binaries")
p.add_argument("--upb-headers", required=True, type=Path, help="protobuf-4.35.1-release/libupb")
p.add_argument("--upb-archive", required=True, type=Path, help="liblibupb.a from protobuf-4.35.1-release")
p.add_argument("--defaults", action="store_true", help="enable the release default feature set for both builds")
p.add_argument("--shuffles", action="store_true", help="also link two LLD text-section layout controls")
a = p.parse_args()
repo, work = a.repo.resolve(), a.work.resolve()
headers, archive = a.upb_headers.resolve(), a.upb_archive.resolve()
pin = "dea4c06a1d353e387face6bcf864925dadac943a"

def check_hash(path, expected):
    actual = hashlib.sha256(path.read_bytes()).hexdigest()
    if actual != expected:
        raise RuntimeError(f"{path}: expected {expected}, found {actual}")

def git_file(path):
    return subprocess.check_output(["git", "-C", repo, "show", f"{pin}:{path}"])

if subprocess.check_output(["protoc", "--version"], text=True).strip() != "libprotoc 35.1":
    raise SystemExit("protoc 35.1 required")
check_hash(headers / "upb/upb.h", "a9fd697a9e280a180019bbf9d2ad735731896093a5a6edef00f88a3a9ce036ec")
check_hash(archive, "428ee54f9a4a8dc6e666143510747b9c8e11d6dca4c9d51c4543d670c526fd7d")
work.mkdir()
crate = work / "source"
crate.mkdir()
with subprocess.Popen(["git", "-C", repo, "archive", pin, "src", "build.rs", "Cargo.toml", "Cargo.lock", "vendor/google/conformance_fds.bin", "README.md"], stdout=subprocess.PIPE) as child:
    subprocess.run(["tar", "xf", "-", "-C", crate], stdin=child.stdout, check=True)
    if child.wait():
        raise SystemExit("git archive failed")

src, out, wire = work/"probe/src", work/"out", work/"wire"
for path in [src,out,wire]:
    path.mkdir(parents=True)
evidence = "docs/evidence/kernel-upb-lifecycle-20261207"
for filename, packet in [("controls", "required-validation"), ("wide", "resolved-fields")]:
    proto = work / f"{filename}.proto"
    proto.write_bytes(git_file(f"{evidence}/{packet}/{filename}.proto"))
    subprocess.run(["protoc","-I",work,"--rust_out="+str(src),"--rust_opt=experimental-codegen=enabled,kernel=upb",proto],check=True)
(src/"cases.rs").write_bytes(git_file("tonic-bench/checked_v4/codec_cases.u.pb.rs"))
for name, expected in [("cases.rs","e46337aa57e11739e462f56fcedcf8f0553fb7a8933356a239893a7f2c0d35af"),
                       ("controls.u.pb.rs","6aa709dd1b4782793888fd01d7f787390666d3c83ffb79eb2d09a0614444d729"),
                       ("wide.u.pb.rs","b4430c18e183627751251dc24dc2c7c19a48128926af59a1033259022df642ce")]:
    check_hash(src/name, expected)
schema=work/"codec_cases.proto"
schema.write_bytes(git_file("proto/codec_cases.proto"))
(src.parent/"wire.bin").write_bytes(subprocess.check_output(["protoc","-I",work,"--encode=cases.Scalars",schema],input=b"id:7 seq:3 ok:true status:STATUS_OK ts:1700000000 lat:1.5\n"))
check_hash(src.parent/"wire.bin","0cf288e21b4b02780f0cb7777586e29299c064dec1ec4cd9fb10636e100c6cd6")
shutil.copy2(here/"probe.rs", src/"main.rs")
shutil.copy2(here/("default.lock" if a.defaults else "probe.lock"), src.parent/"Cargo.lock")
manifest=src.parent/"Cargo.toml"
manifest.write_text('[package]\nname="unknown-storage"\nversion="0.0.0"\nedition="2021"\npublish=false\n[workspace]\n[features]\nmeter=[]\n[dependencies]\nprotobuf={package="pbrs",path='+json.dumps(str(crate))+',default-features='+str(a.defaults).lower()+'}\n')
target=Path(os.environ.get("CARGO_TARGET_DIR",work/"target")).resolve()
env=dict(os.environ,CARGO_TARGET_DIR=str(target),CARGO_INCREMENTAL="0")
for arm in ["stock","candidate"]:
    if arm=="candidate":
        subprocess.run(["patch", "-p1", "-i", here/"single-unknown.patch"], cwd=crate, check=True)
    for kind,extra in [("cpu",[]),("meter",["--features","meter"])]:
        subprocess.run(["cargo","+1.100.0","build","--manifest-path",manifest,"--release","--offline","--locked","-j1",*extra],env=env,check=True)
        dest=out/f"{arm}-{kind}"
        shutil.copy2(target/"release/unknown-storage",dest)
        subprocess.run([dest,"verify"],check=True)
    if a.shuffles:
        for seed in ("23", "71"):
            subprocess.run(["cargo","+1.100.0","rustc","--manifest-path",manifest,"--release","--offline","--locked","-j1","--bin","unknown-storage","--","-C","link-arg=-Wl,--shuffle-sections=.text.*="+seed], env=env,check=True)
            dest=out/f"{arm}-{seed}"
            shutil.copy2(target/"release/unknown-storage",dest)
            subprocess.run([dest,"verify"], check=True)
subprocess.run(["cc","-std=c99","-O3","-DNDEBUG","-isystem",headers,"-isystem",headers/"third_party/utf8_range",here/"peer.c",archive,"-lm","-o",out/"direct-upb"],check=True)
for shape in "known varint two eight many bytes fixed group forward".split():
    data=wire/(shape+".bin")
    data.write_bytes(subprocess.check_output([out/"stock-cpu","wire",shape]))
    subprocess.run([out/"direct-upb","verify",shape,"1",data],check=True)
