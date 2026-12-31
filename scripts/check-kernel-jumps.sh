#!/usr/bin/env bash
# Checks that the parse handlers of src/kernel continue with jumps.
#
# Rust does not promise tail calls. The parser is correct without them, but
# slower, so run this after a compiler update. Needs an x86-64 host.
# usage: scripts/check-kernel-jumps.sh [cargo toolchain, such as +1.85.0]
set -euo pipefail
cd "$(dirname "$0")/.."
target="${CARGO_TARGET_DIR:-target}/kernel-jumps"
trap 'rm -rf "$target"' EXIT
CARGO_TARGET_DIR="$target" cargo "$@" rustc --release --lib --features fixed-kernel --quiet \
    -- --emit asm -C codegen-units=1

find "$target/release" -name 'pbrs*.s' -print | xargs cat | python3 -c '
import re, sys

# Symbols are mangled, so names have their length in front.
handler = re.compile(r"6kernel5parse6engine(4tail|7tail_v3)")
# The loop around the handlers calls the first one.
loop = re.compile(r"(4tail|7tail_v3)5parse")
# Handlers end with one of these. All other calls are to helpers.
targets = re.compile(r"6engine(4tail|7tail_v3|4edge)")
handlers = jumps = 0
problems = []
name = None
for line in sys.stdin:
    label = re.match(r"([^.\s][^\s:]*):", line)
    if label:
        name = label[1] if handler.search(label[1]) and not loop.search(label[1]) else None
        handlers += name is not None
    elif name:
        jumps += bool(re.search(r"\tjmpq?\t\*", line))
        call = re.search(r"\tcallq?\t(.*)", line)
        if call and (targets.search(call[1]) or call[1][0] == "*" and "(%rip)" not in call[1]):
            problems.append(f"{name}: call {call[1]}")
print(*problems, sep="\n")
print(f"{handlers} handlers, {jumps} indirect jumps, {len(problems)} calls that should be jumps")
sys.exit(bool(problems) or handlers < 50 or jumps < handlers)
'
