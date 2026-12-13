"""Inspect optimized x86-64 call frames in the two release builds with GNU binutils."""
import json
from pathlib import Path
import re
from subprocess import check_output


def read(*args):
    return check_output(args, text=True)


def inspect(binary):
    frames = {}
    for section in read("readelf", "-W", "--debug-dump=frames-interp", binary).split("\n\n"):
        span = re.search(r"pc=([0-9a-f]+)\.\.([0-9a-f]+)", section)
        if not span:
            continue
        start, end = (int(value, 16) for value in span.groups())
        frames[start] = (end, section)
    result = {"text": int(read("size", binary).splitlines()[1].split()[0])}
    for line in read("nm", "-CS", binary).splitlines():
        if "DynamicMessage" not in line:
            continue
        if line.endswith("Serialize>::encode::<alloc::vec::Vec<u8>>"):
            name = "encode"
        elif line.endswith("<pbrs::dynamic::DynamicMessage>::compute_size"):
            name = "compute_size"
        else:
            continue
        address, size = (int(word, 16) for word in line.split()[:2])
        assert name not in result
        end, section = frames[address]
        assert end == address + size
        # This measurement requires a stack-pointer-relative CFA throughout.
        pointers = re.findall(r"^\s*[0-9a-f]+\s+([a-z]+)\+([0-9]+)", section, re.M)
        assert {reg for reg, _ in pointers} == {"rsp"}, section
        result[name] = {"symbol_bytes": size, "max_cfa_offset": max(int(n) for _, n in pointers)}
    assert set(result) == {"text", "encode", "compute_size"}
    return result


records = {f"{name}.{debug}": inspect(f"{name}.{debug}")
           for name in ("current", "nested", "access") for debug in (1, 0)}
Path("frames.json").write_text(json.dumps(records, indent=2) + "\n")
