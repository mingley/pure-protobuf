"""Count direct calls to the allocator for each server RPC function."""
from collections import Counter
import gzip
import json
from pathlib import Path

for path in sorted(Path(".").glob("*-32-54-0.profile.gz")):
    sites = Counter()
    with gzip.open(path, "rt") as raw:
        for line in raw:
            if line.startswith("cfn=__rustc::__rust_alloc'"):
                parent = line.split("'")[1].split("::<")[0]
                if parent.startswith("<pbrs_grpc::server::rpc::"):
                    calls, *_ = next(raw).split()
                    sites[parent] += int(calls.removeprefix("calls="))
    role, op, *_ = path.name.split("-")
    print(json.dumps(dict(role=role, op=op, direct_allocations=sites), sort_keys=True))
