import argparse
import gzip
import hashlib
import json
import mmap
import os
from pathlib import Path
import struct
import subprocess
import tempfile


def run(binary, mode, count, args):
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        trace = root / "trace"
        trace.touch()
        row = struct.Struct("=13Q")
        os.truncate(trace, 16 + 16384 * row.size)
        env = dict(os.environ, TOKIO_WORKER_THREADS="2")
        server = subprocess.Popen(
            ["taskset", "-c", str(args.cpu), binary, mode],
            env=dict(env, LD_PRELOAD=str(args.hook.resolve()), RPC_ALLOCS=str(trace)),
            stdout=subprocess.PIPE, text=True,
        )
        try:
            ready = server.stdout.readline().strip()
            assert ready.startswith("READY addr="), ready
            target = root / "result"
            with trace.open("r+b") as handle, mmap.mmap(handle.fileno(),0) as data:
                data[8:16] = struct.pack("=Q", 1)
                subprocess.run(
                    ["taskset", "-c", str(args.cpu), args.client, "load",
                     "--shape=unary", "--transport=native", "--codec=prost",
                     "--compression=identity", "--req-bytes=1024", "--resp-bytes=1024",
                     "--payload-pattern=noise", "--payload-seed=7", "--rate=128",
                     "--max-in-flight=96", "--distribution=constant", "--connections=1",
                     "--duration-secs=5", "--warmup-rpcs=8", "--rpc-count=" + str(count),
                     "--server_addr=" + ready.split("=", 1)[1], "--output=" + str(target)],
                    env=env, check=True, timeout=12, stdout=subprocess.DEVNULL,
                )
                data[8:16] = struct.pack("=Q", 0)
                entries = struct.unpack_from("=Q", data)[0]
                assert entries < 16384
                size = sum(row.unpack_from(data, 16 + i * row.size)[0] for i in range(entries))
            metrics = json.loads(target.read_bytes())
            assert metrics["warmup_successful_rpcs"] == 8
            assert metrics["successful_rpcs"] == metrics["offered_rpcs"] == count
            assert metrics["payload_validation"] == "full-body"
            assert metrics["queue_overflows"] == 0 and metrics["status_errors"] == {}
            mapped = None
            if count == 96:
                message = server.stdout.readline().split()
                assert message[0] == "MAPPED" and message[1] == "104", message
                mapped = list(map(int, message[1:]))
            return dict(calls=count, warm=8, completed=metrics["successful_rpcs"],
                        overflows=metrics["queue_overflows"], mapper=mapped, whole=[entries,size])
        finally:
            server.terminate()
            server.wait(timeout=3)


p = argparse.ArgumentParser()
for key in ["before", "after", "client", "hook", "out"]:
    p.add_argument("--" + key, required=True, type=Path)
p.add_argument("--cpu", type=int, default=4)
args = p.parse_args()
result = {"cells":[], "sha256":{}}
for key in ["before", "after", "client"]:
    result["sha256"][key] = hashlib.sha256(getattr(args,key).read_bytes()).hexdigest()
for mode in ["unread", "read"]:
    for variant, count in [("before",32),("after",32),("after",96),("before",96)]:
        row = run(getattr(args,variant), mode, count, args)
        result["cells"].append(dict(mode=mode, variant=variant, **row))
        print(result["cells"][-1], flush=True)
args.out.write_text(json.dumps(result, indent=2)+"\n")
