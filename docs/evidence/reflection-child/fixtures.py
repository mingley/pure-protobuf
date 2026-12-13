"""Add length-prefix, depth and child payload cases to the PK-18f consumer."""
from pathlib import Path
from subprocess import check_output

main = Path("probe/src/main.rs")
src = main.read_text()
marker = '        "nested",'
assert src.count(marker) == 1
extra = {"child-empty": "child {}", "child-words": "child { words: [" + ", ".join(map(str, range(256))) + "] }"}
for d in (2, 4, 8, 16, 32, 64):
    extra[f"depth-{d}"] = "child {" * d + "code: 42" + "}" * d
for n in (127, 128, 129, 16383, 16384):
    size = n - (2 if n < 130 else 3)
    extra[f"payload-{n}"] = 'child { label: "' + "x" * size + '" }'
for name, text in extra.items():
    wire = check_output(["protoc", "cases.proto", "--encode=study.Samples"], input=text.encode())
    Path(f"{name}.bin").write_bytes(wire)
src = src.replace(marker, marker + "".join(f'\n        "{name}",' for name in extra))

# Bound the expensive depth sweep on every side. Preserve the earlier
# instruction, allocation and timing batches on all 39 original inputs.
def change(old, new):
    global src
    assert src.count(old) == 1
    src = src.replace(old, new)


change("for _ in 0..32 {", """let deep = key.starts_with("depth-");
    for _ in 0..if deep { 4 } else { 32 } {""")
change("batch(256,", "batch(if deep { 16 } else { 256 },")
change("let start = Instant::now();", """let n = if deep { 1024 } else { n };
            let start = Instant::now();""")
change("let mut times = Vec::with_capacity(4096);", """let samples = if deep { 1024 } else { 4096 };
            let mut times = Vec::with_capacity(samples);""")
change("for _ in 0..4096 {", "for _ in 0..samples {")
change("times[2047], times[4055]", "times[samples/2 - 1], times[(samples*99).div_ceil(100) - 1]")
main.write_text(src)
