import os, json,sys,subprocess
from pathlib import Path
root=Path(os.environ["FIXTURE"]).resolve()
p=Path(os.environ['RELEASE_BUILD']).resolve()
fp=json.loads((p/'pbrs-grpc/7fbe3d06cab8eaa5/fingerprint/lib-pbrs_grpc.json').read_text())
toolchain=Path(os.environ['RUST_SYSROOT']).resolve()
args=[str(toolchain/'bin/rustc'),'--crate-name','pbrs_grpc','--edition=2024','--cfg','feature="prost"','--cap-lints','allow','-Copt-level=2','-Ccodegen-units=16','-Cembed-bitcode=no','-Cdebuginfo=0','-Cstrip=debuginfo']
for v in sorted(p.glob('*/*/out')):
 if any(v.glob('*.rlib')) or any(v.glob('*.so')):args+=['-L','dependency='+str(v)]
 if any(v.glob('*.a')):args+=['-L','native='+str(v)]
for _,name,_,h in fp['deps']:
 if name=='build_script_build':continue
 v=next(x for x in p.glob('*/**/fingerprint/lib-'+name) if x.read_text()==h.to_bytes(8,'little').hex())
 if name=='pbrs': v=p/'pbrs/5dc85e8bfa34114c/fingerprint/lib-pbrs'
 a=next((v.parent.parent/'out').glob('lib'+name+'-*.rlib'))
 args+=['--extern',name+'='+str(a)]
args+=['--emit='+('metadata' if 'check' in sys.argv else 'link'),'-o',str(root/('test.rmeta' if 'check' in sys.argv else 'server')),str(root/'pbrs-grpc/src/lib.rs')]
env=dict(os.environ,OUT_DIR=str(p/'pbrs-grpc/0ba53e3b93c384cb/out'), CARGO_PKG_VERSION='0.1.3', TMPDIR=str(root))
subprocess.run(args,check=True,env=env)
