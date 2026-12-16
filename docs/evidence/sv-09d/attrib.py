"""Callgrind edges nearest the producer receive and stream flush, warmups included."""
import gzip
import json
from collections import Counter
from pathlib import Path

for path in sorted(Path(".").glob("*-32-1024-0.profile.gz")):
    role, op, *_ = path.name.split("-")
    labels = Counter()
    with gzip.open(path, "rt") as raw:
        for line in raw:
            if not line.startswith("cfn="):
                continue
            callee = line[4:].split("'")[0]
            if "pbrs_grpc::stream::Streaming<" in callee and ">::recv_many::" in callee:
                label = "recv_many"
            elif "pbrs_grpc::server::drain::flush_batch::" in callee:
                label = "flush"
            elif "as pbrs_grpc::transport::SendStream>::poll_reset" in callee:
                label = "poll_reset"
            else:
                continue
            calls = next(raw)
            assert calls.startswith("calls=")
            labels[label] += int(calls.split()[0][6:])
    print(json.dumps(dict(role=role, op=op, calls=40, edges=labels), sort_keys=True))
