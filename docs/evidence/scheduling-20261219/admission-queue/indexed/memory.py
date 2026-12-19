"""Count registration allocations on the same extracted source as run.py."""
from pathlib import Path
import subprocess
import sys

here = Path(__file__).resolve().parent
print("arm,waiters,phase,token_bytes,calls,requested_bytes")
for arm in ("before", "reuse"):
    root = Path(sys.argv[1]).resolve() / arm
    target = root / "src/bin"
    target.mkdir(exist_ok=True)
    # Keep the allocator out of the timed driver and reuse its audited implementation.
    path = "bench/devloop/compression/src/allocator.rs"
    code = subprocess.check_output(["git", "show", f"48abf11b7ea735897aafdcc0e627f1ac67910aba:{path}"])
    (target / "memory").mkdir(exist_ok=True)
    (target / "memory/allocator.rs").write_bytes(code)
    main = (here / "memory.rs").read_text().replace('mod allocator;', '#[path = "memory/allocator.rs"]\nmod allocator;')
    main = main.replace('include!("queue.rs")', 'include!("../queue.rs")')
    (target / "memory.rs").write_text(main)
    output = subprocess.check_output(["cargo", "run", "--release", "--locked", "--bin", "memory",
                                      "--target-dir", root / "target"], cwd=root, text=True)
    assert len(output.splitlines()) == 49
    for line in output.splitlines():
        print(f"{arm},{line}")
