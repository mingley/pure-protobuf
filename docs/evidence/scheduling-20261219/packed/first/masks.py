"""Summarize static mask sites in the x86-64 release proof binary."""
import hashlib
from pathlib import Path
import subprocess
import sys


def inspect(path):
    symbols = subprocess.check_output(["nm", "-n", "-S", "-C", path], text=True)
    print(f"{path.parent.name} {hashlib.sha256(path.read_bytes()).hexdigest()}")
    for line in symbols.splitlines():
        if "Once>::call_once_force::" in line and "Vec<u32>>>::initialize" in line:
            role = "initializer"
        elif "VarintU32 as pbrs::packed::PackedCodec>::decode" in line and line.endswith("::decode"):
            role = "decoder"
        elif "pbrs::wire::cache_short_32::<u32," in line:
            role = "shared"
        else:
            continue
        address, size = (int(x, 16) for x in line.split()[:2])
        body = subprocess.check_output(["objdump", "-d", "-C", f"--start-address={address}",
                                        f"--stop-address={address + size}", path], text=True)
        print(f"  {role} {address:#x} {size} bytes")
        for instruction in body.splitlines():
            if "pmovmskb" in instruction:
                print(f"    {instruction.split(':')[0].strip()} mask")
            elif "call" in instruction:
                for name in ("malloc", "cache_short_32::<u32", "VarintU32 as pbrs::packed::PackedCodec>::decode"):
                    if name in instruction:
                        print(f"    {instruction.split(':')[0].strip()} call {name}")
                        break


if __name__ == "__main__":
    for arg in sys.argv[1:]:
        inspect(Path(arg))
