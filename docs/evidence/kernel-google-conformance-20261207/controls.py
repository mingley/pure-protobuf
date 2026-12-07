"""Check Edition 2023 binary controls through both unchanged Rust testees and direct C/upb."""
import csv
import io
import struct
import subprocess
import sys
from pathlib import Path

CASES = [
    ("extension string, minimum invalid", "aa0801ff", "OK", "BAD_UTF8"),
    ("extension string, official invalid", "aa0804a0b0c0d0", "OK", "BAD_UTF8"),
    ("extension string, valid", "aa0802cebb", "OK", "OK"),
    ("extension string, empty", "aa0800", "OK", "OK"),
    ("extension bytes, invalid text", "b20801ff", "OK", "OK"),
    ("unregistered field 135", "ba0801ff", "OK", "OK"),
    ("ordinary string, invalid", "7201ff", "BAD_UTF8", "BAD_UTF8"),
    ("ordinary bytes, invalid text", "7a01ff", "OK", "OK"),
]


def varint(n):
    result = bytearray()
    while n > 127:
        result.append(128 | (n & 127))
        n >>= 7
    result.append(n)
    return bytes(result)


def length_field(tag, payload):
    return varint(tag * 8 + 2) + varint(len(payload)) + payload


def response(executable, wire):
    name = b"protobuf_test_messages.editions.TestAllTypesEdition2023"
    req = length_field(1, wire) + bytes([24, 1]) + length_field(4, name)
    out = subprocess.check_output([executable],input=struct.pack("<I",len(req))+req, stderr=subprocess.PIPE)
    size, = struct.unpack("<I",out[:4])
    assert len(out[4:]) == size
    if out[4:] == length_field(3,wire):
        return "OK"
    if out[4:] == length_field(1,b"failed to parse bytes"):
        return "BAD_UTF8"
    raise ValueError(f"unexpected ConformanceResponse {out.hex()}")


def verify(pbrs, google, direct):
    wires = "".join(row[1] + "\n" for row in CASES)
    statuses = subprocess.check_output([direct], input=wires, text=True).splitlines()
    rows = []
    for case, status in zip(CASES, statuses, strict=True):
        label, hx, rust, registered = case
        obs = [response(binary, bytes.fromhex(hx)) for binary in (pbrs,google)] + status.split()
        if obs != [rust, rust, rust, registered]:
            raise ValueError(f"{label}: unexpected outcomes {obs}")
        rows.append((label,hx,*obs))
    out=io.StringIO()
    writer=csv.writer(out,lineterminator="\n")
    writer.writerow(("case","wire_hex","pbrs_rust","google_rust","upb_no_registry","upb_registered"))
    writer.writerows(rows)
    return out.getvalue()


if __name__ == "__main__":
    print(verify(*map(Path,sys.argv[1:])), end="")
