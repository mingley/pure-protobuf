"""Run three driver waits at fixed CPU affinity against the same peer binary."""
import argparse
import gzip
import json
import os
from pathlib import Path
import resource
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
PREVIOUS = HERE.parent / "grpc-driver-pacing"
sys.path.insert(0, str(PREVIOUS))
import replay as pacing
import sweep

ARMS = ("base", "spin", "sleep")
WORKERS = 2
CLIENT_CPU, SERVER_CPU = 1, 4


def sources():
    paths = (Path(__file__), HERE / "sleep.patch", PREVIOUS / "test-samples.patch",
             Path(pacing.__file__))
    return {**sweep.sources(), **{p.name: sweep.measure.digest(p) for p in paths}}


def binaries(directory):
    return {arm: sweep.measure.digest(directory / arm) for arm in ARMS}


def jobs():
    # Reuse the same calls and controls as SB-27j. First forward, then
    # reverse, then alternate rates. Rotate the arms for each exact workload.
    template = [j for j in sweep.jobs() if j["arm"] == "base"]
    normal = [j for j in template if j["block"] == 1]
    for block, indices in enumerate((range(10), reversed(range(10)),
                                     (5, 0, 6, 1, 7, 2, 8, 3, 9, 4))):
        for i in indices:
            order = ARMS if i % 2 == 0 else ARMS[::-1]
            start = (i // 2 + block) % 3
            for arm in order[start:] + order[:start]:
                yield {**normal[i], "block": block + 1, "arm": arm}
    for j in template:
        if j.get("gap_ms"):
            for arm in (ARMS if j["role"] == "tonic" else ARMS[::-1]):
                yield {**j, "block": 4, "arm": arm}


def snapshot():
    # Cumulative totals only include reaped children. No concurrent runners.
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return dict(user_us=round(usage.ru_utime * 1e6), system_us=round(usage.ru_stime * 1e6),
                voluntary=usage.ru_nvcsw, involuntary=usage.ru_nivcsw)


def run(directory, job):
    env = dict(os.environ, TOKIO_WORKER_THREADS=str(WORKERS))
    command = ["taskset", "-c", str(CLIENT_CPU), directory / job["arm"]]
    before = snapshot()
    if "control" in job:
        row = sweep.measure.run(directory / job["arm"], job)
        row.pop("process_cpu_seconds")
        return dict(row, before=before, client_done=snapshot())

    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "metrics.json"
        peer = subprocess.Popen(["taskset", "-c", str(SERVER_CPU), directory / "base",
                                 *job["server"]], env=env, stdout=subprocess.PIPE, text=True)
        try:
            line = peer.stdout.readline().strip()
            if not line.startswith("READY "):
                raise RuntimeError(f"peer did not start: {line}")
            ready = dict(field.split("=", 1) for field in line.split()[1:])
            result = subprocess.run([*command, *job["client"], "--server_addr=" + ready["addr"],
                                     "--output=" + str(path)], env=env, capture_output=True,
                                    text=True, timeout=22)
            # The peer is alive, so only the client has contributed so far.
            client_done = snapshot()
            if not path.exists() or peer.poll() is not None:
                raise RuntimeError(result.stderr or "peer exited early")
        finally:
            peer.terminate()
            peer.wait(timeout=3)
            peer.stdout.close()
        return dict(job=job, ready=ready, exit=result.returncode, stderr=result.stderr.strip(),
                    before=before, client_done=client_done, peer_done=snapshot(),
                    peer_exit=peer.returncode, metrics=json.loads(path.read_bytes()))


def core(cpu):
    path = Path(f"/sys/devices/system/cpu/cpu{cpu}/topology")
    return [int((path / name).read_text()) for name in ("physical_package_id", "core_id")]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="directory containing base, spin and sleep")
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    if args.out.exists() or os.getenv("LD_PRELOAD") or not {CLIENT_CPU, SERVER_CPU} <= os.sched_getaffinity(0):
        parser.error("use a fresh output path on Linux with CPUs 1 and 4 and no preload hooks")
    directory = args.directory.resolve()
    builds = binaries(directory)
    cores = [core(CLIENT_CPU), core(SERVER_CPU)]
    if len(set(builds.values())) != 3 or cores[0] == cores[1]:
        parser.error("need three distinct builds and two separate cores")
    data = dict(binaries=builds, sources=sources(), workers=WORKERS, cores=cores,
                quota=sweep.QUOTA.read_text().strip(), before=sweep.STATS.read_text(), cells=[])
    for job in jobs():
        row = run(directory, job)
        data["cells"].append(row)
        print(job["block"], job["rate"], job.get("role", "control"), job.get("peer", "-"),
              job["arm"], row["exit"], row["metrics"]["scheduling_lag_nanos"]["p50"], flush=True)
    data["after"] = sweep.STATS.read_text()
    if builds != binaries(directory) or data["sources"] != sources():
        raise RuntimeError("experiment changed during the sweep")
    with args.out.open("xb") as out:
        out.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


if __name__ == "__main__":
    main()
