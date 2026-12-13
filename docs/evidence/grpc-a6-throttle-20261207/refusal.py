"""Replay a refusal and two controls against the same grpcio server fixture."""
import json
import subprocess
import sys

import oracle


def compare(native, go):
    for tokens, first in [(4, "U!"), (6, "U!"), (4, "U")]:
        for client, binary in [("native", native), ("grpc-go", go), ("grpcio", None)]:
            # Keep each channel's throttle state in a separate process.
            command = [sys.executable, "-B", __file__, "--case", str(tokens), first]
            if binary:
                command.append(binary)
            row = json.loads(subprocess.check_output(command, timeout=20))
            print(tokens, first, client, row, flush=True)
            retry = client == "grpcio" or first == "U" or tokens == 6
            assert row["terminal"] == ["UNAVAILABLE", "OK" if retry else "UNAVAILABLE"]
            assert row["previous_attempts"] == [[None], [None, "1"] if retry else [None]]


if __name__ == "__main__":
    if sys.argv[1:2] == ["--case"]:
        calls = [(oracle.N, sys.argv[3]), (oracle.L, "UO")]
        oracle.CASES["refusal"] = (int(sys.argv[2]), 1.0, calls)
        oracle.capture("refusal", *sys.argv[4:])
    elif len(sys.argv) == 3:
        compare(*sys.argv[1:])
    else:
        sys.exit("usage: refusal.py /path/to/native /path/to/grpc-go")
