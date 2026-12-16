#!/usr/bin/env bash
# Keep RX-10k's guards for this one loopback fixture. Select the two
# transports, deterministic 1 KiB payloads and no gap or a 10 ms gap.
set -euo pipefail
out=$1
python3 -B - "$out/socket.c" <<'PY'
from pathlib import Path
import sys

s = Path("docs/evidence/rx-10k/socket.c").read_text()
start = s.index('    if (argc < 6')
end = s.index('    char *end;', start)
guard = """    if ((argc != 11 && argc != 12) || strcmp(argv[1], "load-server") ||
        strcmp(argv[2], "--port=0") ||
        (strcmp(argv[3], "--transport=native") && strcmp(argv[3], "--transport=tonic")) ||
        strcmp(argv[4], "--codec=prost") || strcmp(argv[5], "--compression=identity") ||
        (strcmp(argv[6], "--response-channel-depth=1") &&
         strcmp(argv[6], "--response-channel-depth=8")) ||
        strcmp(argv[7], "--req-bytes=1024") || strcmp(argv[8], "--resp-bytes=1024") ||
        strcmp(argv[9], "--payload-pattern=noise") || strcmp(argv[10], "--payload-seed=7") ||
        (argc == 12 && strcmp(argv[11], "--reply-gap-ms=10"))) _exit(110);
"""
with Path(sys.argv[1]).open("x") as f:
    f.write(s[:start] + guard + s[end:])
PY
cc -O2 -Wall -Wextra -Werror -fPIC -shared -pthread "$out/socket.c" -o "$out/writes.so"
