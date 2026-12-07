"""Build the complete entry.rs as an optimized library and its caller separately."""
from pathlib import Path
from subprocess import check_output,run
import hashlib,shutil,sys
repo=Path(sys.argv[1])
base="13ba60a169ec3288cc1675219181a0a1b8ee28fb"
# Replace just the function so the capture can be rebuilt from its immutable base.
before=check_output(['git','-C',repo,'show',base+':pbrs-grpc/src/binlog/entry.rs'],text=True)
start=before.index('fn encode_metadata(')
end=before.index('/// Encode a `google.protobuf.Timestamp` field.')
after=before[:start]+Path('candidate.rs.inc').read_text().rstrip()+'\n\n'+before[end:]
assert hashlib.sha256(after.encode()).hexdigest()=='39f6bca48674da20f4ad71a937faabff374579e47ad2721eb1569138e1637813'
Path('before.rs').write_text(before)
Path('after.rs').write_text(after)
wire=check_output(['git','-C',repo,'show',base+':src/wire.rs'],text=True)
a=wire.index('#[inline(always)]\npub fn varint_len(')
b=wire.index('\n}',a)+2
Path('helper.rs').write_text('pub mod rt {\n'+wire[a:b]+'\n}\n')
opts=['rustc','+1.100.0','--edition=2024','-C','opt-level=3','-C','codegen-units=1','-C','debuginfo=0']
run([*opts,'--crate-type=rlib','--crate-name=pbrs','helper.rs','-o','libpbrs.rlib'],check=True)
for var in ('before','aa','after'):
    shutil.copyfile('before.rs' if var!='after' else 'after.rs','entry.rs')
    run([*opts,'--crate-type=rlib','--crate-name=entry','entry.rs','--extern','pbrs=libpbrs.rlib','-o','libentry.rlib'],check=True)
    for extra in ([],['--cfg','meter']):
        suffix='-meter' if extra else ''
        run([*opts,*extra,'probe.rs','--extern','entry=libentry.rlib','-L','dependency=.','-o',var+suffix],check=True)
