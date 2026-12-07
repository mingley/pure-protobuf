#!/usr/bin/env python3
"""Build the three public generated consumers against one local pbrs source tree."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import os
import shutil
import subprocess

HERE = Path(__file__).resolve().parent


def manifest(name, crate, libc=False):
    dep = '{package="pbrs",path=' + json.dumps(str(crate.resolve())) + '}'
    return (f'[package]\nname="{name}"\nversion="0.0.0"\nedition="2021"\n[workspace]\n'
            f'[dependencies]\nprotobuf={dep}\n' + ('libc="0.2"\n' if libc else ''))


def build(pkg, target, dest):
    data = subprocess.check_output(["cargo", "build", "--release", "--locked", "-j1",
                                    "--manifest-path", pkg/"Cargo.toml", "--bin", target,
                                    "--message-format=json-render-diagnostics"],text=True)
    binary, = (Path(r["executable"]) for r in map(json.loads,data.splitlines())
               if r["reason"]=="compiler-artifact" and r["target"]["name"]==target and r["executable"])
    shutil.copy2(binary, dest)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--repo", type=Path, required=True, help="repository containing the original evidence consumers")
    p.add_argument("--crate", type=Path, required=True, help="stock or patched pbrs crate root")
    p.add_argument("--stage-probe", type=Path, required=True,
                   help="prepared stages probe directory containing src/bin/meter.rs and lib/libmeter.a")
    p.add_argument("--cpp-runtime", type=Path, required=True,
                   help="prepared C++ peer directory containing gen/libcpppeer.so and sysroot/lib")
    p.add_argument("--output", type=Path, required=True, help="shared output for both arms")
    p.add_argument("--arm", choices=("stock","candidate"), required=True)
    a=p.parse_args()
    root=a.output.resolve()
    work=root/a.arm
    work.mkdir(parents=True)
    bins=root/'bin'; bins.mkdir(exist_ok=True)
    os.environ.setdefault('CARGO_TARGET_DIR',str(root/'target'))
    evidence=a.repo.resolve()/'docs/evidence/kernel-upb-lifecycle-20261207'
    seed=a.stage_probe.resolve()
    expected={"src/cases.rs":"e46337aa57e11739e462f56fcedcf8f0553fb7a8933356a239893a7f2c0d35af",
              "src/main.rs":"6752bdf670836755e38d599b9cf336db0bc680907688f43233824a00443cfba3",
              "src/bin/meter.rs":"5d4441776ff37a611022a5fbb2013305640af0e03ff00fdc635de06847d5309a",
              "wire.bin":"0cf288e21b4b02780f0cb7777586e29299c064dec1ec4cd9fb10636e100c6cd6"}
    stage=work/'stages'; stage.mkdir()
    for rel,digest in expected.items():
        src=seed/rel
        if sha256(src.read_bytes()).hexdigest()!=digest:
            raise ValueError(f'unexpected stage input {src}')
        (stage/rel).parent.mkdir(exist_ok=True,parents=True)
        shutil.copy2(src,stage/rel)
    for rel in ("build.rs","Cargo.lock","mini.txt"):shutil.copy2(seed/rel,stage/rel)
    (stage/'lib').symlink_to(seed/'lib',target_is_directory=True)
    (stage/'Cargo.toml').write_text(manifest('pbrs-kernel-lifecycle',a.crate))
    cpp=work/'cpp/rust'
    (cpp/'src').mkdir(parents=True)
    for rel in ('gen','sysroot'):
        (cpp.parent/rel).symlink_to(a.cpp_runtime.resolve()/rel,target_is_directory=True)
    shutil.copy2(evidence/'cpp/main.rs',cpp/'src/main.rs')
    shutil.copy2(evidence/'cpp/build.rs',cpp/'build.rs')
    shutil.copy2(stage/'src/cases.rs',cpp/'src/cases.rs')
    shutil.copy2(stage/'wire.bin',cpp/'wire.bin')
    shutil.copy2(HERE/'cpp.lock',cpp/'Cargo.lock')
    (cpp/'Cargo.toml').write_text(manifest('pbrs-kernel-cpp-slot',a.crate))
    guard=work/'wide/consumer'
    src=guard/'src'; src.mkdir(parents=True)
    protoc=subprocess.check_output(['protoc','--version'],text=True).strip()
    if protoc!='libprotoc 35.1': raise ValueError(f'requires libprotoc 35.1, found {protoc}')
    proto=evidence/'resolved-fields/wide.proto'
    subprocess.run(['protoc',f'-I{proto.parent}',f'--rust_out={src}',
                    '--rust_opt=experimental-codegen=enabled,kernel=upb',proto],check=True)
    shutil.copy2(HERE/'guard.rs',src/'main.rs')
    shutil.copy2(HERE/'guard.lock',guard/'Cargo.lock')
    (guard/'Cargo.toml').write_text(manifest('slot-wide-control',a.crate,libc=True))
    for pkg,target,kind in ((stage,'pbrs-kernel-lifecycle','stage'),(stage,'meter','meter'),
                            (cpp,'pbrs-kernel-cpp-slot','cpp'),(guard,'slot-wide-control','wide')):
        build(pkg,target,bins/f'{a.arm}-{kind}')


if __name__=='__main__':
    main()
