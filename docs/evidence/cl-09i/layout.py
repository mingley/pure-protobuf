"""Inspect the two boxed futures and entry stack reservations on x86-64 Linux."""
from hashlib import sha256
from pathlib import Path
import re
import struct
from subprocess import check_output
import sys


def one(rows):
    value, = rows
    return value


def layout(path):
    data = path.read_bytes()

    def read(*args):
        return check_output([*args, str(path)], text=True).splitlines()

    if data[:6] != b"\x7fELF\x02\x01" or data[18:20] != b"\x3e\x00":
        raise ValueError("need a little-endian x86-64 ELF")
    header = one(s for s in read("readelf", "-SW") if " .data.rel.ro " in s)
    virtual, offset, size = (int(v, 16) for v in header.split("PROGBITS")[1].split()[:3])
    symbols = [line.split(" ", 2) for line in read("nm", "-nC") if " t " in line]
    relocs = [line.split() for line in read("readelf", "-rW") if " R_X86_64_RELATIVE " in line]

    def symbol(prefix, needle=""):
        return one(int(v, 16) for v, _, s in symbols if s.startswith(prefix) and needle in s and "prefer_peer_rejection" not in s)

    def future(poll):
        # The poll method follows drop, size and alignment in these rustc 1.100 vtables.
        at = one(int(t[0], 16) for t in relocs if int(t[-1], 16) == poll)
        if not virtual + 24 <= at < virtual + size:
            raise ValueError("not a .data.rel.ro relocation")
        length, align = struct.unpack_from("<QQ", data, at - virtual + offset - 16)
        if align != 8 or length % align or not 8 <= length <= 65536:
            raise ValueError("unexpected future layout")
        return length

    def stack(addr):
        code = read("objdump", "-d", "--no-show-raw-insn",
                    f"--start-address={addr}", f"--stop-address={addr + 64}")
        # Count the leading saved registers and constant stack reservations only.
        size = 0
        for line in code:
            m = re.match(r"\s*[0-9a-f]+:\s+(.+)", line)
            if not m:
                continue
            op = m[1]
            if op.startswith("push "):
                size += 8
            elif m := re.fullmatch(r"sub\s+\$0x([0-9a-f]+),%rsp", op):
                size += int(m[1], 16)
            elif not re.fullmatch(r"movq\s+\$0x0,\(%rsp\)", op):
                break
        if not size:
            raise ValueError("unknown function prologue")
        return size

    driver = symbol("<client_pbrs::driver::Client>::drive::{closure#0}")
    unary = symbol("<pbrs_grpc::client::channel::Channel>::unary::<", ">::{closure#0}")
    timer = symbol("pbrs_grpc::client::call::first_of_deadline::<pbrs_grpc::rt::TokioRuntime, "
                   "pbrs_grpc::request::Response<", "pbrs_grpc::client::unary::run_unary")
    print("client", sha256(data).hexdigest())
    print("Call future, deadline race", future(unary), future(timer))
    print("Driver, unary poll entry stack", stack(driver), stack(unary))


if __name__ == "__main__":
    for binary in sys.argv[1:]:
        layout(Path(binary))
