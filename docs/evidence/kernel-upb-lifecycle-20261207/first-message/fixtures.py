import re
import subprocess
import sys
from pathlib import Path

source = Path('src/cases.rs').read_text()
desc = re.search(r'cases__Node_msg_init\.0\s*=\s*::protobuf::__internal::runtime::build_mini_table\("([^"]+)"\)', source)
assert desc and desc[1] == '$(P3'
Path('node.mini').write_text(desc[1])
for depth in (2, 4, 8):
    item = f'n:{depth}'
    for k in reversed(range(1, depth)):
        item = f'n:{k} child{{{item}}}'
    proto = Path(sys.argv[1]).resolve()
    wire = subprocess.check_output(['protoc', '-I', str(proto.parent), '--encode=cases.Node', str(proto)], input=item.encode())
    assert len(wire) == 4*depth-2
    Path(f'node{depth}.bin').write_bytes(wire)
