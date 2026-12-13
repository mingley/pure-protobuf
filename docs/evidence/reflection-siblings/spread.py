"""Screen two to nine fields with the original 52-slot Callgrind executable."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

keys = [key.split("/")[0] for key in json.loads(Path("current.json").read_text())
        if key.endswith("/fresh")]
folder = Path("spread")
folder.mkdir()
shutil.copy("profile.py", folder)
for label in sys.argv[1:]:
    for ext in (".1", ".alloc"):
        shutil.copy(label + ext, folder)
os.chdir(folder)

fields = ['syntax="proto3"; package study; message Samples {']
for i in range(1, 10):
    fields += [f"uint32 s{i}={i};", f"repeated uint32 p{i}={i+9};"]
fields += ["Samples child=19;", "uint32 head=20;", "string tail=21;",
           "repeated uint32 plain=22 [packed=false];", "}"]
Path("wide.proto").write_text("\n".join(fields))
proto = ["protoc", "wide.proto"]
subprocess.run([*proto, "--descriptor_set_out=cases.fds"], check=True)

cases = {}
for n in range(2, 10):
    packed = " ".join(f"p{i}:1" for i in range(1, n + 1))
    prefix = packed.rsplit(" ", 1)[0]
    cases[f"scalars-{n}"] = " ".join(f"s{i}:1" for i in range(1, n + 1))
    cases[f"packed-{n}"] = packed
    cases[f"many-{n}"] = " ".join(f"p{i}:[1,127,128,3]" for i in range(1, n + 1))
    cases[f"nested-{n}"] = prefix + " child { s1:1 }"
    cases[f"tail-{n}"] = prefix + ' tail:"hello"'
    cases[f"plain-{n}"] = prefix + " plain:[1,2,3]"
for n in (2, 3, 8, 9):
    cases[f"large-{n}"] = " ".join(f"p{i}:[0,1,2,3,4,5,6,7,8,9]" for i in range(1, n + 1))
for key, text in zip(keys, cases.values(), strict=True):
    wire = subprocess.check_output([*proto, "--encode=study.Samples"], input=text.encode())
    Path(key + ".bin").write_bytes(wire)

subprocess.run([sys.executable, "-B", "profile.py", *sys.argv[1:]], check=True)
for label in sys.argv[1:]:
    stats = json.loads(Path(label + ".json").read_text())
    mapped = {name + "/fresh": stats[key + "/fresh"]
              for name, key in zip(cases, keys, strict=True)}
    Path("../" + label + "-wide.json").write_text(json.dumps(mapped) + "\n")
