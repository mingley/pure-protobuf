"""Collect per-operation cost and per-executable layout outside of the timing runs."""
from hashlib import sha256
import json
from pathlib import Path
from subprocess import check_output
import sys
from tempfile import TemporaryDirectory

from sample import CLIENTS, SIZES, args, select


def output(*cmd):
    return check_output(cmd, text=True)


def layout(binary):
    symbols = {}
    for line in output("nm", "-CS", binary).splitlines():
        parts = line.split(maxsplit=3)
        if len(parts) != 4:
            continue
        address, size, _, name = parts
        if name == "reflection_screen::batch":
            key = "batch"
        elif "pbrs::dynamic::DynamicMessage" in name and name.endswith(">::compute_size"):
            key = "compute_size"
        elif "pbrs::dynamic::DynamicMessage" in name and name.endswith(">::encode_one::<alloc::vec::Vec<u8>>"):
            key = "encode_one"
        else:
            continue
        assert key not in symbols
        symbols[key] = [hex(int(address, 16)), int(size, 16)]
    assert set(symbols) == {"batch", "compute_size", "encode_one"}, symbols
    return {"sha256": sha256(Path(binary).read_bytes()).hexdigest(),
            "text": int(output("size", binary).splitlines()[1].split()[0]), "symbols": symbols}


def run(client, side, debug):
    cost = args(client, side, debug, "cost")
    alloc = select(client, output(*args(client, side, debug, "alloc")))
    rows = {}
    with TemporaryDirectory(dir=".") as temp:
        prefix = Path(temp) / "batch"
        observed = output(
            "valgrind", "--tool=callgrind", "--quiet", "--read-inline-info=yes",
            "--compress-pos=no", "--compress-strings=no", "--separate-callers=12",
            "--dump-before=reflection_screen::batch", "--dump-after=reflection_screen::batch",
            f"--callgrind-out-file={prefix}", *cost,
        )
        sizes = select(client, observed)
        for i, row in enumerate(observed.splitlines(), 1):
            key, size = row.split()
            if key not in alloc:
                continue
            assert int(size) == SIZES[key] == alloc[key][0] and sizes[key] == [int(size)]
            profile = Path(f"{prefix}.{2 * i}")
            lines = profile.read_text().splitlines()
            assert "desc: Trigger: --dump-after=reflection_screen::batch" in lines and "events: Ir" in lines
            instructions, = [int(x.split()[-1]) for x in lines if x.startswith("summary: ")]
            rows[key] = [int(size), instructions, *alloc[key][1:]]
            if key == "one/reuse":
                # Include the stack rooted at the measured batch for each build.
                frames = flame.frames_for(profile)
                stack = {" | ".join(k): v for k, v in frames.items()}
                assert stack["reflection_screen::batch"] > 0
                if client == "original" and debug == "1" and side != "peer":
                    flame.draw(profile)
                    profile.with_suffix(".svg").replace(f"{side}.svg")
    assert rows.keys() == alloc.keys()
    return {"costs": rows, "stack": stack}


if __name__ == "__main__":
    if not __debug__ or len(sys.argv) != 1:
        sys.exit("usage: python3 -B profile.py")
    # Reuse the prior study's inclusive frame parser and SVG renderer.
    sys.path.insert(0, str(Path.cwd()))
    import flame

    results = {}
    for client in CLIENTS:
        for mode in ("0", "1"):
            records = {}
            for side in ("base", "trial", "peer"):
                command = args(client, side, mode, "cost")
                record = run(client, side, mode)
                if side != "peer":
                    record.update(layout(command[0]))
                records[side] = record
                print(client, mode, side, record["costs"]["one/reuse"], flush=True)
            results[f"{client}.{mode}"] = records
    Path("profiles.json").write_text(json.dumps(results, indent=2) + "\n")
