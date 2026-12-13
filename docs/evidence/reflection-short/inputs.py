"""Keep the PK-18e vector operations and fixtures. Vary only the fixed-width fields."""
from pathlib import Path
from subprocess import check_output

here = Path(__file__).resolve().parent
prior = here.parent / "reflection-packed-20261213"
probe = (prior / "probe.rs").read_text()
first = probe.index("    for case in [")
end = probe.index("        let wire =", first)
cases = [name.strip().strip('"') for name in
         probe[first:end].split("[", 1)[1].split("]", 1)[0].strip(", \n").split(",")]
assert len(cases) == 14 and all(Path(case + ".bin").is_file() for case in cases)

# Preserve the original loop, clock, and measurement code, including data checks.
for count in (1, 7, 8, 9, 15, 16, 17):
    words = " ".join(f"words: {n}" for n in range(count))
    doubles = " ".join(f"readings: {x}" for x in ([1.5, -0.0, -0.25, 0.125] * 5)[:count])
    for kind, text in (
        ("words", words),
        ("double", doubles),
        ("several", 'ids: [0, -1, 2] ' + words + ' ' + doubles + ' flags: [true, false] label: "ok"'),
    ):
        name = f"{kind}-{count}"
        wire = check_output(["protoc", "cases.proto", "--encode=study.Samples"], input=text.encode())
        Path(name + ".bin").write_bytes(wire)
        cases.append(name)
# Keep all siblings and existing first elements fixed when changing cardinalities.
for nw, nd in ((0, 0), (1, 1), (1, 2), (2, 2), (2, 1)):
    name = f"control-{nw}-{nd}"
    text = ('ids: [0, -1, 2] flags: [true, false] label: "ok" '
            + " ".join(f"words: {n}" for n in range(1, nw + 1)) + " "
            + " ".join(f"readings: {x}" for x in [1.5, -0.0][:nd]))
    wire = check_output(["protoc", "cases.proto", "--encode=study.Samples"], input=text.encode())
    if (nw, nd) == (2, 1):
        assert wire == Path("several.bin").read_bytes()
    else:
        Path(name + ".bin").write_bytes(wire)
        cases.append(name)
assert len(set(cases)) == 39
body = "    for case in [\n" + "".join(f'        "{name}",\n' for name in cases) + "    ] {\n"
source = probe[:first] + body + probe[end:]
marker = "        assert_eq!(buffer, wire);"
assert source.count(marker) == 1
source = source.replace(marker, marker + """
        let length = format!("{case}/length");
        if peer {
            measure(&length, mode, wire.len(), || {
                black_box(black_box(&reflected).encoded_len());
            });
        } else {
            measure(&length, mode, wire.len(), || {
                black_box(black_box(&native).serialized_len());
            });
        }""")
Path("probe/src/main.rs").write_text(source)
