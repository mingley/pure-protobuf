"""Run the repeated-wire fixture through protoc 35.1 and Python upb 7.35.1."""
import csv
from pathlib import Path
import subprocess
import tempfile

from google import protobuf
from google.protobuf import descriptor_pool, descriptor_pb2, message_factory
from google.protobuf.internal import api_implementation
from google.protobuf.message import DecodeError


def main():
    repo = Path(__file__).resolve().parents[3]
    cases = repo / "tests/proof/codec_benchmark/tests/repeated_wire.tsv"
    version = subprocess.check_output(["protoc", "--version"], text=True).strip()
    if (version, protobuf.__version__, api_implementation.Type()) != (
        "libprotoc 35.1", "7.35.1", "upb"
    ):
        raise SystemExit(__doc__)
    proto = ["-I", str(repo / "proto"), "codec_cases.proto"]
    with tempfile.TemporaryDirectory() as directory:
        output = Path(directory) / "schema.bin"
        subprocess.run(["protoc", *proto, f"--descriptor_set_out={output}"], check=True)
        schema = descriptor_pb2.FileDescriptorSet.FromString(output.read_bytes())
    pool = descriptor_pool.DescriptorPool()
    pool.Add(schema.file[0])
    ids = message_factory.GetMessageClass(pool.FindMessageTypeByName("cases.Ids"))
    covered = set()
    with cases.open() as source:
        for row in csv.DictReader(source, delimiter="\t"):
            covered.add(row["case"])
            wire = bytes.fromhex(row["hex"])
            decoded = subprocess.run(
                ["protoc", *proto, "--decode=cases.Ids"], input=wire, capture_output=True
            )
            if decoded.returncode == 0:
                if decoded.stdout.splitlines() != [b"ids: 1", b"ids: 7"]:
                    raise ValueError((row, decoded.stdout))
                cpp = "ok"
            elif b"Failed to parse input" in decoded.stderr:
                cpp = "err"
            else:
                raise RuntimeError(decoded.stderr)
            try:
                message = ids.FromString(wire)
            except DecodeError:
                upb = "err"
            else:
                if list(message.ids) != [1, 7] or message.SerializeToString() != b"\x0a\x02\x01\x07":
                    raise ValueError((row, message))
                upb = "ok"
            print(row["case"], "protoc", cpp, "upb", upb)
            if not cpp == upb == row["peers"]:
                raise ValueError(row)
    if len(covered) != 10:
        raise ValueError(f"expected 10 distinct cases, got {len(covered)}")


if __name__ == "__main__":
    main()
