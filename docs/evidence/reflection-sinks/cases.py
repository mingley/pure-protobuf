"""Generate packed fields with a one- or two-byte length via C++ protoc."""
from pathlib import Path
from subprocess import check_call, check_output

proto = ["protoc", "cases.proto"]
check_call([*proto, "--descriptor_set_out=cases.fds"])
for n in (1, 16, 32, 256):
    for kind, field, values in [
        ("fixed32", "words", range(n)),
        ("double", "readings", ([1.5, -0.0, -0.25, 0.125] * 64)[:n]),
    ]:
        text = "".join(f"{field}: {value}\n" for value in values)
        wire = check_output([*proto, "--encode=study.Samples"], input=text.encode())
        Path(f"{kind}-{n}.bin").write_bytes(wire)
