"""Add thread-clock samples at the two existing RX-10q native markers."""
from hashlib import sha256
from pathlib import Path
import sys

BASE = "f2c126f33b1537c825a59fa4c522b09d963892de1dff3d0220a6d471e40cc03a"


def instrument(path):
    if sha256(path.read_bytes()).hexdigest() != BASE:
        raise ValueError("expected original RX-10q marks.rs")
    source = path.read_text()
    for target, replacement in [
        ("const N: usize = 39;", "const N: usize = 45;"),
        ("    let cpu_end = ns(ClockId::ThreadCPUTime);", """    // Bracket the existing poll-exit CPU sample with two wall reads.
    let lower = if !submit { now() } else { 0 };
    let cpu_end = ns(ClockId::ThreadCPUTime);"""),
        ("        fields[32].store(wall_end, Release);", """        fields[39].store(lower, Relaxed);
        fields[40].store(cpu_end, Relaxed);
        fields[41].store(tid(), Relaxed);
        fields[32].store(wall_end, Release);"""),
        ("    record(id, 22);", """    // The original stage 22 still marks dispatch of this child's wake.
    let lower = now();
    let cpu = ns(ClockId::ThreadCPUTime);
    record(id, 22);
    let fields = row(id).unwrap();
    fields[42].store(lower, Relaxed);
    fields[43].store(cpu, Relaxed);
    fields[44].store(tid(), Release);"""),
    ]:
        if source.count(target) != 1:
            raise ValueError("missing or repeated site")
        source = source.replace(target, replacement)
    path.write_text(source)


if __name__ == "__main__":
    instrument(Path(sys.argv[1]) / "rxmark/marks.rs")
