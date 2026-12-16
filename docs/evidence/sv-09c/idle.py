"""Connect a local idle client to the 100 KiB test worker without an RPC."""
import json
import resource
import socket
import subprocess
import sys
import time

resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
for role in sys.argv[1:]:
    cmd = [f"{role}/time", "serve", "102400"]
    with subprocess.Popen(
        cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    ) as p:
        try:
            host, port = p.stdout.readline().strip().split(":")
            assert host == "127.0.0.1"
            with socket.create_connection((host, int(port)), timeout=3):
                time.sleep(.1)
                exited = p.poll() is not None
            stdout, stderr = p.communicate(input="\n", timeout=5)
            if p.returncode == 0:
                assert stdout.split()[0] == "0"
            print(json.dumps(dict(
                role=role, stack_size=102400, request_bytes=0, exited_while_idle=exited,
                exit_status=p.returncode, overflow="has overflowed its stack" in stderr,
            )))
        finally:
            if p.poll() is None:
                p.kill()
