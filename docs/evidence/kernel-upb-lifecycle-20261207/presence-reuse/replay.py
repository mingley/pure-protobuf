"""Build the pinned generated consumer and C/upb control in a new directory."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

here = Path(__file__).resolve().parent
args = argparse.ArgumentParser(description=__doc__)
args.add_argument("--repo", required=True, type=Path)
args.add_argument("--work", required=True, type=Path)
args.add_argument("--upb-headers", required=True, type=Path)
args.add_argument("--upb-archive", required=True, type=Path)
a = args.parse_args()
repo, work = a.repo.resolve(), a.work.resolve()
headers, archive = a.upb_headers.resolve(), a.upb_archive.resolve()
pin = "ef55ff1be55fdbbb393ad89d677a1741c4ecb466"
evidence = "docs/evidence/kernel-upb-lifecycle-20261207"
def git_file(name):
    return subprocess.check_output(["git", "-C", repo, "show", f"{pin}:{name}"])
def hash_file(path, hexhash):
    if hashlib.sha256(path.read_bytes()).hexdigest() != hexhash:
        raise ValueError(f"Unexpected file hash for {path}")
if subprocess.check_output(["protoc", "--version"],text=True).strip() != "libprotoc 35.1":
    raise SystemExit("protoc 35.1 required")
hash_file(archive, "428ee54f9a4a8dc6e666143510747b9c8e11d6dca4c9d51c4543d670c526fd7d")
hash_file(headers/"upb/upb.h", "a9fd697a9e280a180019bbf9d2ad735731896093a5a6edef00f88a3a9ce036ec")
work.mkdir()
src, crate, out = work/"probe/src", work/"core", work/"out"
for path in [src,crate,out]:
    path.mkdir(parents=True)
with subprocess.Popen(["git","-C",repo,"archive",pin,"src","Cargo.toml","Cargo.lock","build.rs","README.md","vendor/google/conformance_fds.bin"],stdout=subprocess.PIPE) as tar:
    subprocess.run(["tar","xf","-","-C",crate],stdin=tar.stdout,check=True)
    if tar.wait():
        raise RuntimeError("git archive failed")
for name, subdir in [("controls", "required-validation"), ("wide", "resolved-fields")]:
    schema=work/(name+".proto")
    schema.write_bytes(git_file(f"{evidence}/{subdir}/{name}.proto"))
    subprocess.run(["protoc","-I",work,"--rust_out="+str(src),"--rust_opt=experimental-codegen=enabled,kernel=upb",schema],check=True)
(src/"cases.rs").write_bytes(git_file("tonic-bench/checked_v4/codec_cases.u.pb.rs"))
(src.parent/"Cargo.lock").write_bytes(git_file(evidence+"/unknown-first/probe.lock"))
schema=work/"codec_cases.proto"
schema.write_bytes(git_file("proto/codec_cases.proto"))
(src.parent/"wire.bin").write_bytes(subprocess.check_output(["protoc","-I",work,"--encode=cases.Scalars",schema],input=b"id:7 seq:3 ok:true status:STATUS_OK ts:1700000000 lat:1.5\n"))
meta=json.loads((here/"builds.json").read_text())
for path in [src/"cases.rs", src/"controls.u.pb.rs", src/"wide.u.pb.rs", src.parent/"wire.bin", src.parent/"Cargo.lock"]:
    hash_file(path,meta["inputs"][path.name])
shutil.copy2(here/"probe.rs",src/"main.rs")
(src/"bin").mkdir()
shutil.copy2(here/"allocations.rs",src/"bin/allocations.rs")
manifest=src.parent/"Cargo.toml"
manifest.write_text('[package]\nname="unknown-storage"\nversion="0.0.0"\nedition="2021"\n[workspace]\n[features]\nmeter=[]\n[dependencies]\nprotobuf={package="pbrs",path="../core",default-features=false}\n')
target=Path(os.environ.get("CARGO_TARGET_DIR",work/"target")).resolve()
env=dict(os.environ,CARGO_TARGET_DIR=str(target),CARGO_INCREMENTAL="0")
for arm in ("stock","candidate"):
    if arm=="candidate":
        subprocess.run(["patch", "-p1"], cwd=crate, input=gzip.decompress((here / "candidate.patch.gz").read_bytes()), check=True)
    for mode,name,features in [("cpu","unknown-storage",[]),("meter","unknown-storage",["--features","meter"]),("trace","allocations",[])]:
        subprocess.run(["cargo","+1.100.0","build","--manifest-path",manifest,"--bin",name,"--release","--locked","--offline","-j1",*features],env=env,check=True)
        dest=out/f"{arm}-{mode}"
        shutil.copy2(target/"release"/name,dest)
        subprocess.run([dest] if mode=="trace" else [dest,"verify"],check=True)
        if mode=="meter":
            subprocess.run([dest,"cold"],check=True)
peer=work/"peer.c"
peer.write_bytes(git_file(evidence+"/unknown-first/peer.c"))
subprocess.run(["cc","-std=c99","-O3","-DNDEBUG","-isystem",headers,"-isystem",headers/"third_party/utf8_range",peer,archive,"-lm","-o",out/"upb"],check=True)
for s,data in [("known",src.parent/"wire.bin"),("forward",work/"forward.bin")]:
    if s=="forward":
        data.write_bytes(subprocess.check_output([out/"stock-cpu","wire","forward"]))
    subprocess.run([out/"upb","verify",s,"1",data],check=True)
