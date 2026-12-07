"""Emit the schema and fixtures used by the C copy peer."""
import hashlib
import json
from pathlib import Path
import re
import sys

rust = Path(sys.argv[1]).read_text()
fixtures = Path(sys.argv[2])
for name in ("Empty", "Scalars", "Name", "Node"):
    field = f"cases__{name}_msg_init"
    descriptor, = re.findall(field + r'\.0\s*=\s*::protobuf::__internal::runtime::build_mini_table\("(.*?)"\)', rust)
    print(f'static const char DESC_{name}[] = {json.dumps(descriptor)};')
for name, file, digest in (
    ("scalars", "wire.bin", "0cf288e21b4b02780f0cb7777586e29299c064dec1ec4cd9fb10636e100c6cd6"),
    ("node4", "node4.bin", "9ead82001668348802d9016de7c5ad61320cacd92b4ab55f2f483c0e77ded063"),
):
    contents = (fixtures / file).read_bytes()
    assert hashlib.sha256(contents).hexdigest() == digest, file
    print(f'static const unsigned char wire_{name}[] = {{{", ".join(map(str, contents))}}};')
