#!/usr/bin/env python3
"""Rebuild Google's two Rust testees and verify their conformance and registry controls."""
import argparse
import csv
import gzip
import json
import os
from pathlib import Path
import re
import shutil
import subprocess

from controls import verify

HERE=Path(__file__).resolve().parent
FILES={
    'conformance_rust_proto':'conformance/conformance.proto',
    'test_messages_edition2023_rust_proto':'conformance/test_protos/test_messages_edition2023.proto',
    'test_messages_edition_unstable_rust_proto':'conformance/test_protos/test_messages_edition_unstable.proto',
    'test_messages_proto2_editions_rust_proto':'editions/golden/test_messages_proto2_editions.proto',
    'test_messages_proto3_editions_rust_proto':'editions/golden/test_messages_proto3_editions.proto',
    'test_messages_proto2_rust_proto':'google/protobuf/test_messages_proto2.proto',
    'test_messages_proto3_rust_proto':'google/protobuf/test_messages_proto3.proto',
}
for wkt in ('any','duration','empty','field_mask','struct','timestamp','wrappers'):
    FILES['wkt_'+wkt]='google/protobuf/'+wkt+'.proto'


def output(args):
    return subprocess.check_output(args,text=True).strip()


def build_sources(args, work):
    upstream=args.upstream.resolve()
    expected=json.loads((HERE/'builds.json').read_text())
    for path,pin in ((args.pbrs,expected['pbrs']),(upstream,expected['protobuf'])):
        if output(['git','-C',path,'rev-parse','HEAD']) != pin:
            raise ValueError(f'{path} must be checked out at {pin}')
    if output(['protoc','--version'])!='libprotoc 35.1':
        raise ValueError('requires protoc 35.1')
    mapping=work/'map'
    mapping.write_text(''.join(f'crate::{name}\n1\n{schema}\n' for name,schema in FILES.items()))
    modules=[]
    for name,schema in FILES.items():
        dest=work/'gen'/name
        dest.mkdir(parents=True)
        subprocess.run(['protoc',f'-I{upstream}/src',f'-I{upstream}',f'--rust_out={dest}',
                        f'--rust_opt=experimental-codegen=enabled,kernel=upb,crate_mapping={mapping}',schema],check=True)
        mod,=dest.rglob('generated.rs')
        modules.append(f'#[allow(nonstandard_style, unused)] #[path={json.dumps(str(mod))}] mod {name};')
    driver=upstream/'conformance/conformance_rust.rs'
    binaries=[]
    for arm,package in [('pbrs','official-testee-1476'),('google','google-rust-upb-35')]:
        d=work/arm
        (d/'src').mkdir(parents=True)
        dependency=('{package="pbrs",path='+json.dumps(str(args.pbrs.resolve()))+',default-features=false}'
                    if arm=='pbrs' else '"=4.35.1-release"')
        (d/'Cargo.toml').write_text(f'[package]\nname="{package}"\nversion="0.0.0"\nedition="2021"\n'
                                   f'[workspace]\n[dependencies]\nprotobuf={dependency}\n')
        (d/'src/main.rs').write_text('\n'.join(modules)+f'\ninclude!({json.dumps(str(driver))});\n')
        shutil.copyfile(HERE/(arm+'.lock'), d/'Cargo.lock')
        cmd=['cargo','build','--locked','-j1','--manifest-path',d/'Cargo.toml','--message-format=json-render-diagnostics']
        messages=[json.loads(l) for l in output(cmd).splitlines()]
        exe,=(Path(m['executable']) for m in messages if m['reason']=='compiler-artifact' and m.get('executable')
              and m['target']['name']==package)
        binaries.append(exe)
    meta=json.loads(output(['cargo','metadata','--locked','--format-version=1','--manifest-path',d/'Cargo.toml']))
    dep,=(p for p in meta['packages'] if p['name']=='protobuf' and p['version']=='4.35.1-release'
          and p['source']=='registry+https://github.com/rust-lang/crates.io-index')
    m,=(m for m in messages if m['reason']=='build-script-executed' and m['package_id']==dep['id'])
    lib=Path(m['out_dir'])
    assert 'static=libupb' in m['linked_libs'] and f'native={lib}' in m['linked_paths']
    include=Path(dep['manifest_path']).parent/'libupb'
    cgen=work/'cext'
    cgen.mkdir()
    proto=FILES['test_messages_edition2023_rust_proto']
    subprocess.run(['protoc',f'-I{upstream}',f'-I{upstream}/src',f'--upb_minitable_out={cgen}',proto],check=True)
    direct=work/'direct-upb'
    source=cgen/proto.replace('.proto','.upb_minitable.c')
    subprocess.run([os.environ.get('CC','cc'),'-std=c99','-O0',f'-I{cgen}',f'-I{include}',
                    f'-I{include}/third_party/utf8_range',source,HERE/'extension.c',lib/'liblibupb.a','-o',direct],check=True)
    return [*binaries,direct]


def compare(runner, binaries, work):
    with (HERE/'suites.csv').open() as f:
        rows=list(csv.DictReader(f))
    by_case=gzip.decompress((HERE/'cases.csv.gz').read_bytes()).decode().splitlines()
    expected_cases=[(r['official_test_name'],r['response_variant']) for r in csv.DictReader(by_case)]
    for arm,exe in zip(('pbrs','google'),binaries[:2],strict=True):
        for mode,flags in [('required',[]),('required-verbose',['--verbose']),('recommended',['--enforce_recommended'])]:
            dest=work/(arm+'-'+mode)
            dest.mkdir()
            proc=subprocess.run([runner,*flags,'--maximum_edition','2023','--output_dir',dest,exe],
                                stdout=subprocess.PIPE,stderr=subprocess.STDOUT,check=False,text=True)
            (dest/'runner.log').write_text(proc.stdout)
            expected=[r for r in rows if r['backend']==arm and r['invocation']==mode and r['result']!='NOT_RUN']
            lines=re.findall(r'^CONFORMANCE SUITE (\w+): (\d+) successes, (\d+) skipped, (\d+) expected failures, (\d+) unexpected failures\.',proc.stdout,re.M)
            assert proc.returncode==int(expected[0]['exit']) and lines==[
                tuple(r[k] for k in ('result','successes','skipped','expected_failures','unexpected_failures')) for r in expected]
            warning=r'^(?:WARNING|ERROR), test=([^:]+):'
            assert re.findall(warning,proc.stdout,re.M)==['Recommended.Editions.ProtobufInput.RejectInvalidUtf8.String.Extension']
            if mode=='required-verbose':
                actual=[]
                for name,resp in re.findall(r'^conformance test: name=(.*?), request=.*?, response=(.*)$',proc.stdout,re.M):
                    kind=re.search(r'\b(protobuf_payload|json_payload|text_payload|skipped|parse_error|serialize_error|runtime_error|timeout_error):',resp)
                    actual.append((name,kind[1] if kind else 'other'))
                assert actual == expected_cases
    assert verify(*binaries)==(HERE/'controls.csv').read_text()
    print(f'Both backends match the recorded suites and {len(expected_cases)} response variants. All extension controls match.')


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--runner',required=True,type=Path)
    parser.add_argument('--work',required=True,type=Path,help='fresh output directory')
    parser.add_argument('--pbrs',type=Path)
    parser.add_argument('--upstream',type=Path)
    parser.add_argument('--binaries',nargs=3,type=Path,metavar=('PBRS','GOOGLE','DIRECT_C'))
    args=parser.parse_args()
    if not args.binaries and not (args.pbrs and args.upstream):
        parser.error('source rebuild requires --pbrs and --upstream')
    work=args.work.resolve()
    work.mkdir()
    os.environ.setdefault('CARGO_TARGET_DIR',str(work/'target'))
    binaries=[p.resolve() for p in args.binaries] if args.binaries else build_sources(args,work)
    compare(args.runner.resolve(),binaries,work)
