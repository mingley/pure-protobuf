"""Report consumer text and per-function x86-64 unwind offsets with GNU binutils."""
import json
from pathlib import Path
import re
from subprocess import check_output


def read(*args):
    return check_output(args, text=True)


def inspect(binary):
    frames = {}
    common = {}
    for entry in read("readelf", "-W", "--debug-dump=frames-interp", binary).split("\n\n"):
        cie = re.search(r"^([0-9a-f]+) .* CIE ", entry, re.M)
        if cie:
            common[int(cie[1], 16)] = entry
        span = re.search(r"FDE cie=([0-9a-f]+) pc=([0-9a-f]+)\.\.([0-9a-f]+)", entry)
        if span:
            parent, start, end = (int(n, 16) for n in span.groups())
            frames[start] = (end, parent, entry)

    result = {"text": int(read("size", binary).splitlines()[1].split()[0])}
    for line in read("nm", "-CS", binary).splitlines():
        if "pbrs::dynamic::grouped_fixed_len" in line:
            name = "fixed_" + line.split("closure#")[1].split("}")[0]
        elif "pbrs::dynamic::DynamicMessage" in line and line.endswith(">::compute_size"):
            name = "compute_size"
        elif "pbrs::dynamic::DynamicMessage" in line and line.endswith(
            (">::encode_one::<alloc::vec::Vec<u8>>", ">::encode_fields::<alloc::vec::Vec<u8>>")
        ):
            name = line.split(">::encode_")[-1].split("::")[0]
            name = "encode_" + name
        else:
            continue
        address, size = (int(word, 16) for word in line.split()[:2])
        end, parent, entry = frames[address]
        assert end == address + size and name not in result
        # An FDE with no rows inherits the common entry's CFA rule throughout.
        if len(entry.strip().splitlines()) == 1:
            entry = common[parent]
        offsets = re.findall(r"^\s*[0-9a-f]+\s+([a-z]+)\+([0-9]+)", entry, re.M)
        assert {reg for reg, _ in offsets} == {"rsp"}, entry
        result[name] = {"symbol_bytes": size, "max_cfa_offset": max(int(n) for _, n in offsets)}
    assert {"compute_size", "encode_one", "encode_fields"} <= result.keys()
    assert sum(k.startswith("fixed_") for k in result) == (0 if binary.startswith("shape") else 6)
    return result


records = {f"{name}.{debug}": inspect(f"{name}.{debug}")
           for name in ("current", "checked", "shape") for debug in (1, 0)}
Path("frames.json").write_text(json.dumps(records, indent=2) + "\n")
