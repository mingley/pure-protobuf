"""Append 12 ordered controls to the exact PK-18ad consumer inputs."""
import json
from pathlib import Path
import subprocess

names = """fieldname1 field_name2 _field_name3 field__name4_ field0name5 field_0_name6
fieldName7 FieldName8 field_Name9 Field_Name10 FIELD_NAME11 FIELD_name12
__field_name13 __Field_name14 field__name15 field__Name16""".split()


def cases():
    for n in (2, 8, 16):
        known = {name: i for i, name in enumerate(names[:n], 1)}
        values = " ".join(f"{k}: {v}" for k, v in known.items()).encode()
        wire = subprocess.check_output(["protoc", "--descriptor_set_in=legacy.fds",
                                        "--encode=protobuf_test_messages.proto3.TestAllTypesProto3"],
                                       input=values).hex()
        extras = {"responseSize": 7, **{f"unknown{i:02}": 1 for i in range(n - 1)}}
        for label, pairs, schema, mode, expected in (
            ("known", known, "legacy", "strict", wire),
            ("ignore", extras, "grpc", "ignore", "1007"),
        ):
            for order in ("asc", "desc"):
                obj = dict(sorted(pairs.items(), reverse=order == "desc"))
                text = json.dumps(obj, separators=(",", ":"))
                yield f"{label}-{n}-{order} {schema} {mode} {expected} {expected} {text}\n"


if __name__ == "__main__":
    with Path("cases.txt").open("a") as out:
        out.writelines(cases())
