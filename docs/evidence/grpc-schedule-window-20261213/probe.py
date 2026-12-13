"""Check scheduled call counts against one Tonic/Prost server. No timing claims."""
import argparse
import json
from pathlib import Path
from subprocess import PIPE, Popen, run
from tempfile import TemporaryDirectory

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("binary", type=Path)
parser.add_argument("--baseline", action="store_true", help="show incomplete counts without failing")
args = parser.parse_args()
binary = args.binary.resolve()
# At 5,000/s the 11th and 12th arrivals from the fixed reference vector
# in load.rs fall at 2,316,648 and 2,529,998 ns, on either side of 2.5 ms.
constant = ["--rate=8000", "--duration=0.004"]
poisson = ["--distribution=poisson", "--rate=5000", "--seed=104372539623704", "--duration=0.0025"]
cases = [
    ("constant", constant, 32),
    ("traced", [*constant, "--trace-offers=32"], 32),
    ("poisson", poisson, 11),
    ("count", ["--rate=1000", "--duration=1", "--rpc-count=4"], 4),
    ("slow", [*constant, "--shape=server_stream", "--stream-msgs=2", "--resp-bytes=64",
              "--max-in-flight=1", "--trace-offers=8"], 32),
]
with TemporaryDirectory() as work, Popen(
    [binary, "load-server", "--port=0", "--transport=tonic", "--codec=prost", "--reply-gap-ms=50"],
    stdout=PIPE, text=True,
) as server:
    try:
        ready = server.stdout.readline().split()
        assert ready[0] == "READY", ready
        fields = dict(x.split("=", 1) for x in ready[1:])
        assert fields["transport"] == "tonic" and int(fields["reply_gap_ms"]) == 50, fields
        print("client case due offered completed rejected exit")
        for client in ("native", "tonic"):
            for name, options, due in cases:
                out = Path(work) / f"{name}-{client}.json"
                result = run([binary, "load", "--server_addr=" + fields["addr"],
                              "--codec=prost", "--transport=" + client, "--warmup-rpcs=2",
                              "--output=" + str(out), *options], capture_output=True, timeout=20)
                assert out.is_file(), result
                m = json.loads(out.read_text())
                offered, completed, rejected = m["offered_rpcs"], m["completed_rpcs"], m["queue_overflows"]
                print(client, name, due, offered, completed, rejected, result.returncode)
                assert m["dispatched_rpcs"] == m["successful_rpcs"] == completed
                assert offered == completed + rejected and m["unstarted_rpcs"] == rejected
                assert not m["unfinished_rpcs"] and not m["failed_rpcs"] and not m["timeouts"]
                assert result.returncode == int(rejected > 0)
                if "offer_trace" in m:
                    trace = m["offer_trace"]
                    assert len(trace["offers"]) + trace["omitted"] == offered
                    for i, entry in enumerate(trace["offers"]):
                        assert entry["scheduled_ns"] == i * 125_000
                if not args.baseline:
                    assert offered == due and "first_unoffered_ns" not in m
                    assert bool(rejected) == (name == "slow")

        if not args.baseline:
            # Ten thousand 1 ns slots with a single permit. This is an
            # intentional generator overload, unrelated to server capacity.
            out = Path(work) / "partial.json"
            run_result = run([binary, "load", "--server_addr=" + fields["addr"],
                              "--transport=native", "--codec=prost", "--warmup-rpcs=2",
                              "--rate=1000000000", "--duration=0.00001",
                              "--max-in-flight=1", "--trace-offers=8", "--output=" + str(out)],
                             capture_output=True, timeout=20)
            assert run_result.returncode == 1 and out.is_file(), run_result
            partial = json.loads(out.read_text())
            count = partial["offered_rpcs"]
            assert count == partial["first_unoffered_ns"] and 4096 <= count < 10000
            assert count == partial["dispatched_rpcs"] + partial["queue_overflows"]
            assert count == 8 + partial["offer_trace"]["omitted"]
            assert b"incomplete open-loop schedule" in run_result.stdout + run_result.stderr
            print(f"generator overload: first missing arrival at {count} ns, exit 1")
    finally:
        server.terminate()
