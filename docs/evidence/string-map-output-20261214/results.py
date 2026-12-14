"""Validate both links before comparing a candidate to its matching baseline."""
import re

from collect import CASES
from report import BUILDS, work


def sizes(folder):
    source, digest, first, second = (folder / "size.txt").read_text().splitlines()
    values = tuple(map(int, [source, first, second]))
    if not re.fullmatch(r"[0-9a-f]{64}  -", digest) or min(values) <= 0:
        raise ValueError(f"bad size record in {folder}")
    print(f"{folder.name}: generated {source} bytes, text {first}/{second} bytes")
    return digest


def record_build(hashes, seen):
    for binaries in hashes.values():
        for sha in binaries.values():
            if sha in seen:
                raise ValueError("repeated executable across builds or links")
            seen.add(sha)


def show(here, targets):
    base_hashes, baseline = work(here / "base")
    seen = set()
    record_build(base_hashes, seen)
    digest = sizes(here / "base")
    generated = set()
    for label in ("outline", "short"):
        trial = here / label
        hashes, candidate = work(trial)
        record_build(hashes, seen)
        # The second trial changes only the runtime helper.
        generated.add(sizes(trial))
        if digest in generated or len(generated) != 1:
            raise ValueError("unexpected generated source across trials")
        print("case                 pbrs Ir     Prost Ir  candidate Ir      Ir change   allocs/bytes")
        misses, losses = set(), set()
        for case in CASES:
            rows = []
            for link in BUILDS:
                key = f"{link}/{case}/pbrs/rpc"
                old, new = baseline[key], candidate[key]
                peer = baseline[f"{link}/{case}/prost/rpc"]
                peer_trial = candidate[f"{link}/{case}/prost/rpc"]
                if any(row[1:] != old[1:] for row in (peer, new, peer_trial)):
                    raise ValueError(f"allocation difference at {key}")
                if old[1:] != baseline[f"old/{case}/pbrs/rpc"][1:]:
                    raise ValueError(f"mismatched allocation counts across links for {case}")
                if case in targets and new[0] > 0.98 * old[0]:
                    misses.add(case)
                if new[0] > 1.01 * old[0]:
                    losses.add(case)
                rows.append((old[0], peer[0], new[0], (new[0]/old[0] - 1)*100))

            def pair(i):
                a, b = (r[i] for r in rows)
                return f"{a:g}" if a == b else f"{a:g}/{b:g}"

            print(f"{case:19} {pair(0):>8} {pair(1):>12} {pair(2):>12} "
                  f"{rows[0][3]:+6.2f}/{rows[1][3]:+6.2f}%   {old[1]:g}/{old[2]:g}")
        print("Targets below 2% savings:", ", ".join(sorted(misses)) or "none")
        print("Regressions over 1%:", ", ".join(sorted(losses)) or "none")
