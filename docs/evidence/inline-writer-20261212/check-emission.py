"""Check the two plugin outputs and the matching build.rs consumer sources."""
import argparse
from pathlib import Path
import re

FILES = {
    "packet.rs": "Id",
    "controls.rs": "Present",
    "probe/wrappers.rs": "Int64Value",
    "probe/codec_cases.rs": "Id",
    "proof/codec_cases.rs": "Id",
}
WRITER = b"    pub fn write_to("


def check(name, expected, hint):
    base = (Path("base") / name).read_bytes()
    trial = (Path("candidate") / name).read_bytes()
    marker = hint + WRITER
    if trial.count(marker) != 1 or trial.replace(marker, WRITER) != base:
        raise ValueError(f"{name} changed outside one inline attribute")
    impls = re.findall(rb"^impl (\w+) \{$", trial[:trial.index(marker)], re.MULTILINE)
    if not impls or impls[-1].decode() != expected:
        raise ValueError(f"{name} annotated the wrong type")
    print(name, expected, len(base), len(trial))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--regular", action="store_true", help="check #[inline] instead of #[inline(always)]")
    hint = b"    #[inline]\n" if parser.parse_args().regular else b"    #[inline(always)]\n"
    for file, message in FILES.items():
        check(file, message, hint)
