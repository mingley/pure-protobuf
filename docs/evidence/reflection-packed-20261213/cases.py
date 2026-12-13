"""Build canonical wires through protoc. All nonempty long cases have 256 elements."""
import subprocess
from pathlib import Path

proto = ["protoc", "cases.proto"]
subprocess.run([*proto, "--descriptor_set_out=cases.fds"], check=True)
values = {
    "empty": ("ids", []),
    "one": ("ids", [1]),
    "short": ("ids", range(16)),
    "ids": ("ids", range(256)),
    "mixed": ("ids", [-1, 0, 127, 128, -2147483648, 1, 16384, 2147483647] * 32),
    "wide": ("ids", [-1] * 256),
    "words": ("words", range(256)),
    "double": ("readings", [1.5, -0.0, -0.25, 0.125] * 64),
    "sint": ("deltas", range(-128, 128)),
    "bool": ("flags", ["true", "false"] * 128),
    "expanded": ("expanded", range(256)),
}
for case, (field, items) in values.items():
    text = "".join(f"{field}: {value}\n" for value in items)
    Path(case + ".bin").write_bytes(subprocess.check_output([*proto, "--encode=study.Samples"], input=text.encode()))

for case, text in {
    "scalar": 'code: 200 label: "ready"',
    "several": 'ids: [0, -1, 2] words: [1, 2] readings: [1.5] flags: [true, false] label: "ok"',
    "nested": 'code: 42 child { ids: [1, 2, 3] flags: [false, true] }',
}.items():
    Path(case + ".bin").write_bytes(subprocess.check_output([*proto, "--encode=study.Samples"], input=text.encode()))
