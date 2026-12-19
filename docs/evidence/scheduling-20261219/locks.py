"""Count sampled CPU stacks traversing the stream engine's slow lock path."""
import gzip
from pathlib import Path

for file in sorted(Path(__file__).with_name("profiles").glob("*.stacks.gz")):
    total = contended = 0
    with gzip.open(file, "rt") as source:
        for line in source:
            stack, weight = line.rstrip().rsplit(" ", 1)
            total += int(weight)
            if "::streams::streams::Inner>>::lock_slow" in stack:
                contended += int(weight)
    print(file.name, contended, total, f"{contended / total:.1%}")
