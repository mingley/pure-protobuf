"""Cross-check allocation counters with calls in the actual timing executable."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

from cycles import BATCH, CASES, VERSIONS


def trace(binary, peer, words, sink, batches, path):
    subprocess.run([
        "valgrind", "--quiet", "--tool=callgrind", "--compress-pos=no",
        "--compress-strings=no", "--separate-callers=12", "--dump-instr=yes",
        f"--callgrind-out-file={path}", str(binary), peer, str(words), sink, str(batches)
    ], check=True, stdout=subprocess.DEVNULL)
    calls = Counter()
    for line in path.read_text().splitlines():
        if line.startswith("cfn="):
            context = line[4:]
        elif line.startswith("calls="):
            name, _, stack = context.partition("'")
            if name not in {"malloc", "calloc", "realloc", "free"}:
                continue
            if stack.startswith("cycle::main'"):
                site = "main"
            elif "::packed_bytes" in stack:
                site = "packed"
            else:
                site = "other"
            calls[f"{name}.{site}"] += int(line.split()[0][6:])
    return calls


def compare(data, path):
    for case, samples in zip(CASES, data["cases"], strict=True):
        words, sink = case
        if case != (samples["words"], samples["sink"]):
            raise ValueError(case)
        for version in VERSIONS:
            build, peer = ("base", "prost") if version == "prost" else (version, "pbrs")
            binary = Path(f"{build}.cycle.cpu").resolve()
            first, second = [trace(binary, peer, words, sink, n, path) for n in (8, 16)]
            diff = second.copy()
            diff.subtract(first)
            if min(diff.values()) < 0 or not any(diff.values()):
                raise ValueError((case, version, diff))
            counted = sum(row[0] for row in samples["allocations"][version]) / (8 * BATCH)
            yield dict(words=words, output=sink, version=version, counter_per_message=counted,
                       # Eight new message batches include one outer Vec per batch.
                       delta_for_512_messages={k: v for k, v in sorted(diff.items()) if v})


def report(data):
    expected = [(n, sink, v) for n, sink in CASES for v in VERSIONS]
    print("words sink build counter-calls timing-binary-calls per message")
    for key, entry in zip(expected, data["rows"], strict=True):
        calls = entry["delta_for_512_messages"]
        if (entry["words"], entry["output"], entry["version"]) != key or min(calls.values()) < 0:
            raise ValueError(entry)
        if any(k.split(".")[0] not in {"malloc", "calloc", "free"} for k in calls):
            raise ValueError("recheck realloc accounting")
        total = sum(n for k, n in calls.items() if not k.startswith("free."))
        frees = sum(n for k, n in calls.items() if k.startswith("free."))
        # Each batch also allocates a Vec holding its 64 empty messages.
        per_message, remainder = divmod(total - 8, 8 * BATCH)
        if total != frees or per_message < 0 or remainder:
            raise ValueError(entry)
        print(*key, entry["counter_per_message"], per_message)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--capture", type=Path, help="stage measurements from cycles.py")
    args = parser.parse_args()
    if args.capture:
        if args.path.exists():
            parser.error("use a new output path")
        with tempfile.TemporaryDirectory() as tmp:
            data = dict(
                sha256={name: hashlib.sha256(Path(name).read_bytes()).hexdigest()
                        for name in ("base.cycle.cpu", "trial.cycle.cpu")},
                rows=list(compare(json.loads(args.capture.read_text()), Path(tmp) / "calls")),
            )
        with args.path.open("x") as output:
            json.dump(data, output, indent=2)
            output.write("\n")
    report(json.loads(args.path.read_text()))
