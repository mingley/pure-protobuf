"""Isolate the four-reply TLS observation using one core per endpoint."""
import argparse
import gzip
import json
import os
from pathlib import Path
import runpy
import select
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
BENCH = runpy.run_path("scripts/grpc-load-smoke.py")
TLS = {"alpn": "h2", "cipher": "TLS13_AES_128_GCM_SHA256", "version": "TLSv1.3"}
COUNT = 16384
ORDER = ["native", "tonic", "tonic", "native"] * 2


def check(row, peer):
    if row["peer"] != peer:
        raise ValueError("unexpected server order")
    m = row["metrics"]
    BENCH["validate_metrics"](m)
    payload = dict(payload_pattern="noise", payload_validation="full-body", payload_seed=7,
                   payload_request_bytes=1024, payload_response_bytes=1024)
    expected = dict(transport=peer, compression="identity", response_channel_depth="8",
                    **{k: str(v) for k, v in payload.items()})
    if not expected.items() <= row["ready"].items() or not payload.items() <= m.items():
        raise ValueError("server or payload mismatch")
    if row["client_tls"] != [TLS] or row["server_tls"] != ([TLS] if peer == "native" else []):
        raise ValueError("unexpected TLS handshake")
    if not (m["warmup_successful_rpcs"] == 32 and
            m["successful_rpcs"] == m["first_response_samples"] == COUNT):
        raise ValueError("missing RPCs or first responses")
    first, end = (m[key + "_latency_nanos"] for key in ["first_response", "e2e"])
    if any(d["histogram"]["total_count"] != COUNT for d in (first, end)):
        raise ValueError("missing samples")
    if any(first[k] > end[k] for k in ("p50_nanos", "p99_nanos", "max_nanos")):
        raise ValueError("first response after completion")


def handshakes(text, role):
    prefix = "TLS_" + role + " "
    return [json.loads(s[len(prefix):]) for s in text.splitlines() if s.startswith(prefix)]


def trial(binary, peer, folder, shared):
    common = ["--codec=prost", "--compression=identity", "--req-bytes=1024", "--resp-bytes=1024",
              "--payload-pattern=noise", "--payload-seed=7"]
    certs = Path("pbrs-grpc/tests/tls_data")
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    server_cmd = ["taskset", "-c", "0-3" if shared else "4", binary, "load-server", "--port=0", f"--transport={peer}",
                  "--response-channel-depth=8", f"--tls-cert={certs}/server.crt",
                  f"--tls-key={certs}/server.key", *common]
    with (folder / "server.log").open("w+") as log, subprocess.Popen(
        server_cmd, env=env, stdout=subprocess.PIPE, stderr=log, text=True
    ) as server:
        try:
            if not select.select([server.stdout], [], [], 10)[0]:
                raise TimeoutError("server readiness")
            ready = dict(word.split("=", 1) for word in server.stdout.readline().split()[1:])
            client = subprocess.run([
                "taskset", "-c", "0-3" if shared else "1", binary, "load", "--transport=native", *common,
                "--shape=server_stream", "--stream-msgs=4", "--connections=1", "--max-in-flight=8",
                "--distribution=closed", f"--rpc-count={COUNT}", "--duration-secs=15",
                "--warmup-rpcs=32", "--first-response-latency", f"--tls-ca={certs}/ca.crt",
                "--tls-server-name=localhost", "--server_addr=" + ready["addr"],
                f"--output={folder}/metrics.json"
            ], env=env, text=True, capture_output=True, timeout=30, check=True)
            if server.poll() is not None:
                raise RuntimeError("server exited")
        finally:
            BENCH["stop"](server)
    return dict(peer=peer, ready=ready, metrics=json.loads((folder / "metrics.json").read_text()),
                client_tls=handshakes(client.stderr, "CLIENT"),
                server_tls=handshakes((folder / "server.log").read_text(), "SERVER"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build", type=Path, help="clean source checkout's verified timing build")
    parser.add_argument("--shared", action="store_true", help="allow both peers to use CPUs 0–3")
    parser.add_argument("--data", type=Path, help="saved report or fresh destination with --build")
    parser.add_argument("--reference", type=Path, default=HERE / "tls/timing.json")
    args = parser.parse_args()
    if args.data is None:
        args.data = HERE / ("first-shared.json.gz" if args.shared else "first-reply.json.gz")
    ref = json.loads(args.reference.read_text())
    if args.build:
        if args.data.exists() or os.environ.get("LD_PRELOAD"):
            parser.error("choose a new --data path and run without instrumentation")
        binary = args.build.resolve() / "rpc-bench"
        info = BENCH["verified_build"](binary.with_name("build.json"), binary, Path.cwd(),
                                        require_allocation_counts=False)
        if (info["allocation_counts"] or info["binary_sha256"] != ref["binary_sha256"]
                or info["source"] != ref["source"]):
            raise ValueError("expected the same timing binary")
        data = dict(source=info["source"], binary_sha256=info["binary_sha256"], cells=[], shared=args.shared)
        for peer in ORDER:
            with tempfile.TemporaryDirectory() as temp:
                row = trial(binary, peer, Path(temp), args.shared)
            check(row, peer)
            data["cells"].append(row)
        args.data.write_bytes(gzip.compress(json.dumps(data).encode(), mtime=0))
    data = json.loads(gzip.decompress(args.data.read_bytes()))
    if any(data[k] != ref[k] for k in ("source", "binary_sha256")):
        raise ValueError("different source or binary")
    if data.get("shared", False) != args.shared:
        raise ValueError("different CPU placement")
    print("block server RPC/s first p50/p99 µs end p50/p99 µs")
    for i, (row, peer) in enumerate(zip(data["cells"], ORDER, strict=True)):
        check(row, peer)
        m = row["metrics"]
        print(i // 2 + 1, peer, round(m["throughput_qps"]),
              *(round(m[k + "_latency_nanos"][q + "_nanos"] / 1000, 1)
                for k in ("first_response", "e2e") for q in ("p50", "p99")))


if __name__ == "__main__":
    main()
