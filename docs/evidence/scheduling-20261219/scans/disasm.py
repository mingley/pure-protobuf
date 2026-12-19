"""Summarize x86-64 objdump output for the actual scan binaries."""
import hashlib
import re
import subprocess
import sys
from pathlib import Path

bins, ref = map(Path,sys.argv[1:])
def disassembly(binary):
    return subprocess.check_output(["objdump","-dC","--no-show-raw-insn",str(binary)],text=True)
def function(assembly, name):
    pattern = r"(?m)^([0-9a-f]+) <"+re.escape(name)+r">:\n([\s\S]*?)\n\n"
    m = re.search(pattern,assembly)
    assert m,name
    return m[1], m[2].splitlines()
def normalize(line):
    instruction = line.split("\t")[-1].split("#")[0].strip()
    instruction = re.sub(r"^((?:call|j[a-z]+)\s+)[0-9a-f]+ <",r"\1<",instruction)
    return re.sub(r"-?0x[0-9a-f]+\(%rip\)", "OFFSET(%rip)", instruction)
print("kernel_bench::scan with local symbols retained and instruction addresses, branch targets, RIP displacements and comments omitted")
for role in ("before","chosen","empty-last","inline-header","absent-verified","frame-header-probe-absent"):
    assembly = disassembly(bins/role)
    addr, lines = function(assembly, "kernel_bench::scan")
    norm = "\n".join(map(normalize,lines))
    print(role,addr,len(lines),"instructions",hashlib.sha256(norm.encode()).hexdigest())
for role in ("before","chosen","empty-last","inline-header"):
    assembly = disassembly(bins/role)
    for method in ("values","single"):
        name = "<kernel_bench::generated::internal_do_not_use_batch::Batch>::"+method
        addr, lines = function(assembly,name)
        print("\n"+role,name,"first 22 instructions")
        for line in lines[:22]: print(line)
    for name in (
        "<pbrs::runtime::layout::owned::State>::verified",
        "<kernel_bench::generated::internal_do_not_use_batch::Batch as pbrs::message::Serialize>::serialize",
        "<kernel_bench::generated::internal_do_not_use_batch::Batch as pbrs::runtime::reflect::UpbGetMessagePtrMut>::try_load_fresh",
    ):
        addr, lines = function(assembly, name)
        norm = "\n".join(map(normalize,lines))
        print("\n"+role,name,addr,len(lines),"instructions including padding",hashlib.sha256(norm.encode()).hexdigest())
        if name.endswith("::verified"):
            for line in lines[:18]:
                print(line)
assembly = disassembly(ref/"upb-fast")
addr, lines = function(assembly,"scan")
print("\nC upb FASTTABLE scan repeated field lookup")
for i,line in enumerate(lines):
    if "movzwl 0x4(%rax),%eax" in line:
        print("\n".join(lines[i:i+8]))
