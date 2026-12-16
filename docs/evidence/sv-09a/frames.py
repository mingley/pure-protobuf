"""Read the emitted x86-64 prologues under review, excluding the return PC."""
import json
import re
import subprocess
import sys


def output(*cmd):
    return subprocess.check_output(cmd, text=True)


for role in sys.argv[1:]:
    binary = f"{role}/time"
    seen = set()
    for line in output("nm", "-SC", "--defined-only", binary).splitlines():
        match = re.match(
            r"([0-9a-f]+) [0-9a-f]+ [tT] <pbrs_grpc::server::rpc::Rpc>::"
            r"(write_bidi_response|client_streaming|bidi_streaming|unary|server_streaming)::<",
            line,
        )
        if not match:
            match = re.match(r"([0-9a-f]+) [0-9a-f]+ [tT] prep_srv::(main)$", line)
        if not match:
            continue
        pc, method = match.groups()
        if method in seen:
            raise ValueError(f"check duplicate symbol {method}")
        seen.add(method)
        text = output("objdump", "-d", "--no-show-raw-insn",
                      f"--start-address=0x{pc}", f"--stop-address={int(pc,16) + 256}", binary)
        frame = 0
        for instruction in re.findall(r"^\s*[0-9a-f]+:\s+(.+)$", text, re.M):
            reserve = re.match(r"sub\s+\$0x([a-f0-9]+),%rsp", instruction)
            if reserve:
                frame += int(reserve[1], 16)
            elif instruction.startswith("push "):
                frame += 8
            elif not re.match(r"movq\s+\$0x0,\(%rsp\)", instruction):
                break
        assert frame > 0
        print(json.dumps(dict(role=role, method=method, address=pc, prologue_bytes=frame)))
    assert {"bidi_streaming", "client_streaming", "write_bidi_response"} <= seen
