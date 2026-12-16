"""Check completion with a 256 KiB main-thread stack. No timing scores."""
from pathlib import Path
import json
import os
from runpy import run_path
import sys
from tempfile import TemporaryDirectory


def run(binaries):
    runner = run_path("docs/evidence/cl-09h/paired.py")
    peer = Path(os.environ["GRPC_BENCH_ROOT"]).resolve() / "bin/server-go"
    payload = Path(os.environ["SX_GRPC_DIR"]).resolve() / "codec/data/small.pb"
    cpu = [os.environ.get("SCPU", "0,1,2"), os.environ.get("CCPU", "3")]
    assert runner["cpu_sets"](*cpu) <= os.sched_getaffinity(0)
    files = {"server-go": peer, "small.pb": payload}
    files.update({k: Path("pbrs-grpc/tests/tls_data") / k for k in ("server.crt", "server.key", "ca.crt")})
    assert runner["hashes"](files)["small.pb"] == runner["SMALL"]
    with TemporaryDirectory() as tmp:
        for variant, raw in zip(runner["VERSIONS"], binaries, strict=True):
            client = Path(raw).resolve(strict=True)
            wrapper = Path(tmp) / variant
            wrapper.write_text('#!/bin/bash\nset -eu\nulimit -s 256\ntest "$(ulimit -s)" = 256\n'
                               'exec "$STACK_CLIENT" "$@"\n')
            wrapper.chmod(0o700)
            files[variant] = wrapper
            os.environ["STACK_CLIENT"] = str(client)
            print(variant, runner["hashes"]({"client": client})["client"], flush=True)
            for mode, load in runner["CASES"]:
                tags = dict(impl="go", cores=str(len(cpu[0].split(","))), transport=mode, load=load,
                            variant=variant, rep="1", **{"pass": "time", "client": "pbrs"})
                row = json.loads(runner["sample"](tags, files, cpu, Path(tmp)))
                runner["validate"](row, tags)
                print(mode, row["in_flight"], row["calls"], row["errors"], flush=True)


if __name__ == "__main__":
    run(sys.argv[1:])
