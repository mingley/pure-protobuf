"""Capture the locked consumer on Linux. Run in the directory built by build.sh."""
from pathlib import Path
from runpy import run_path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
m = SimpleNamespace(**run_path(str(HERE.parent / "reflection-short-read/results.py")))
WIDTHS = (2, 8, 64, 256, 1024, 4096)
INPUTS = ("register", "file")
VERSIONS = ("earlier", "current", "tree")
ARMS = [(v, s) for s in INPUTS for v in VERSIONS] + [("current", "peer")]


def invoke(cpus, version, source, width, mode, readers=1):
    kind = "metered" if mode == "alloc" else "clocked"
    tools = ["taskset", "-c", cpus]
    symbol = "reflection_screen::batch"
    if mode == "cost":
        tools += ["valgrind", "--tool=callgrind", "--quiet", "--dump-before=" + symbol,
                  "--dump-after=" + symbol, "--callgrind-out-file=poolcost"]
    out = m.run(*tools, f"./{version}-large-{kind}", mode, source, str(readers), str(width))
    result = {}
    for j, line in enumerate(out.splitlines()):
        key, *values = line.split()
        if mode == "cost":
            if not j:
                assert key == "setup"
                continue
            dump = Path(f"poolcost.{j*2}").read_text()
            assert "desc: Trigger: --dump-after=" + symbol in dump and "events: Ir" in dump
            value, = [int(l.split()[1]) for l in dump.splitlines() if l.startswith("summary: ")]
            result[key] = value
        else:
            result[key] = list(map(int, values))
    return result


def capture():
    names = [f"{v}-large-{kind}" for v in VERSIONS for kind in ("clocked", "metered")]
    names += [f"pool{n}.fds" for n in WIDTHS]
    data = dict(sha256=m.hash_files(names + ["large/src/main.rs", "large/Cargo.lock"]),
                versions=[m.run(tool, "--version") for tool in ("rustc", "protoc", "valgrind", "python3")],
                cpu=next(l.split(": ")[1] for l in Path("/proc/cpuinfo").read_text().splitlines()
                         if l.startswith("model name")),
                quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(), readings={}, trials=[])
    for version, source in ARMS:
        data["readings"][source + "." + version] = {
            n: {mode: invoke("4", version, source, n, mode) for mode in ("alloc", "cost")}
            for n in WIDTHS}
        print("cost", source, version, flush=True)
    for single, four in (("4", "1-4"), ("3", "0-3")):
        trial = dict(cpus=[single, four], start=m.counters(), blocks=[])
        for step in range(4):
            arms = ARMS[step // 2:] + ARMS[:step // 2]
            configs = [(single, 1), (four, 4)]
            widths = WIDTHS
            if step % 2:
                arms.reverse()
                configs.reverse()
                widths = widths[::-1]
            block = {}
            for cpus, readers in configs:
                block[readers] = {s + "." + v: {
                    n: invoke(cpus, v, s, n, "time", readers) for n in widths} for v, s in arms}
            trial["blocks"].append(block)
            print("timed", single, four, step, flush=True)
        trial["end"] = m.counters()
        data["trials"].append(trial)
    m.save("pools.json.gz", data)


if __name__ == "__main__":
    capture()
