"""Repeat timing with the verified executables. Keep the original run intact."""
import os
from pathlib import Path
import sys

from results import HERE, hash_files, load, programs, report, save, timing

if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--capture":
        os.chdir(sys.argv[2])
        data = load("mixed.json.gz")
        assert not Path("repeat-mixed.json.gz").exists()
        assert data["programs"] == {k: list(v) for k, v in programs().items()}
        assert hash_files(data["sha256"]) == data["sha256"]
        assert data["quota"] == Path("/sys/fs/cgroup/cpu.max").read_text().strip()
        data.update(timing(programs(), 2 * len(programs())))
        save("repeat-mixed.json.gz", data)
        report("repeat-mixed.json.gz")
    elif len(sys.argv) == 1:
        report(HERE / "repeat-mixed.json.gz")
    else:
        raise SystemExit("usage: repeat.py [--capture MIXED_DIRECTORY]")
