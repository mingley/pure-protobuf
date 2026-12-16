"""Compare disassembly shape after normalizing instruction and reference addresses."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

patterns = {
    "parse_loop": r"measure::<.+::p::__gen_codec_cases_proto::Ids, .+::main::\{closure#14\}>::\{closure#0\}$",
    "merge": r"::p::__gen_codec_cases_proto::Ids>::merge_bytes$",
    "wire": r"<pbrs::lazy::Wire>::from_slice$",
    "drop_ids": r"drop_glue::<.+::p::__gen_codec_cases_proto::Ids>$",
    "drop_storage": r"drop_glue::<pbrs::packed::PackedInner<pbrs::packed::VarintI64>>$",
}


def normalized(asm):
    asm = re.split(r"\s+#\s+[0-9a-f]+\s", asm)[0]
    asm = re.sub(r"-?0x[0-9a-f]+\(%rip\)", "disp(%rip)", asm)
    asm = re.sub(r"^([a-z]+)\s+[0-9a-f]+ (<.*>)$", r"\1 \2", asm)
    return " ".join(asm.split())


def capture(binary):
    symbols = subprocess.check_output(["nm", "-SC", binary], text=True)
    text = subprocess.check_output(["objdump", "-dC", "--no-show-raw-insn", binary], text=True)
    lines = [(int(pc, 16), normalized(op)) for pc, op in re.findall(
        r"^\s*([0-9a-f]+):\s+([^\n]+)", text, re.MULTILINE)]
    data = {}
    for key, pattern in patterns.items():
        found = [s for s in symbols.strip().splitlines() if re.search(pattern, s)]
        if not found:
            continue
        assert len(found) == 1, found
        pc, length, kind, _ = found[0].split(maxsplit=3)
        start, size = int(pc, 16), int(length, 16)
        block = [op for addr, op in lines if start <= addr < start + size]
        assert block
        digest = hashlib.sha256("\n".join(block).encode()).hexdigest()
        data[key] = dict(start=hex(start), size=size, instructions=len(block), normalized_sha256=digest)
    return data


if __name__ == "__main__":
    for binary in sys.argv[1:]:
        result = capture(binary)
        assert {"parse_loop", "merge", "wire"} <= set(result)
        Path(binary+".asm.json").write_text(json.dumps(result, indent=2)+"\n")
        print(binary)
        for name, data in result.items():
            print(name, data["start"], data["size"], data["instructions"], data["normalized_sha256"][:12])
