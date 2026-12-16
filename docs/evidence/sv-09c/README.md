# Server request future experiment

**Held.** On `c1637bc` a 100 KiB Tokio worker accepted an idle TCP connection.
With the [experimental patch](held.patch) it ran out of stack before the
first RPC. [Idle connection control](idle.jsonl) · [104 KiB controls](check-104.jsonl)

Sharing one pinned request future saved a single allocation per RPC.
The median slopes for 32 to 512 calls saved 40 requested bytes on unary,
download and upload, and 56 on bidirectional. On the 54-byte fixture,
instructions per RPC rose by 1.76%, 0.85%, 0.40% and 1.50% respectively.
The smaller future did not reduce the stack needed to accept a connection.
All 19 [focused tests](tests.log) passed. Stop before timing or interop.
Any follow-up must check stack use at accept as well as while polling an RPC.

Run `python3 -B gate.py` here to check the saved controls. For an isolated
Linux reproduction with Valgrind and Rust 1.100.0, run the commands below
from this directory. The worker probe deliberately tests a small stack in
a child process. Change `CPU` to a free local core as needed.

```sh
export root="$(git rev-parse --show-toplevel)"
out=$(mktemp -d)
cp *.sh *.py *.rs *.patch hashes.txt "$out/"
(cd "$out" && ulimit -c 0 && CPU=2 bash replay.sh)
```
