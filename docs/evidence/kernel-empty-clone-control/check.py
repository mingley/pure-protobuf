"""Validate the saved clone profiles, code placement and discarded pilots."""
import json
from pathlib import Path
from statistics import median

from cross import SIZES, timing

HERE = Path(__file__).resolve().parent


def profiles():
    binaries = set()
    peers = set()
    lines = (HERE/"branches.jsonl").read_text().splitlines()
    cells = [(i, a) for i in (1, 2) for a in ("base", "fast")]
    for (build, arm), profile in zip(cells, map(json.loads, lines), strict=True):
        pins = {path: sha for sha, path in map(str.split, (HERE/f"build-{build}.sha256").read_text().splitlines())}
        assert (profile["build"], profile["arm"]) == (build, arm)
        assert profile["binary"] == pins[f"bytes/{arm}/time"]
        binaries.add(profile["binary"])
        peers.add(pins["peer"])
        loop = profile["loop"]
        assert [s.split()[1] for s in loop] == ["cmpb", "jne", "cmp", "jne", "add", "cmp", "jne"]
        assert int(loop[0].split(":")[0], 16) % 32 == 0
        assert loop[1].split()[-1] == loop[3].split()[-1]
        assert loop[-1].split()[-1] == loop[0].split(":")[0]
        rows = profile["rows"]
        assert [r["case"] for r in rows] == list(SIZES)
        for r in rows:
            assert r["requests"] == r["frees"] > 0 and r["bytes"] > 0
            assert 0 <= r["Bcm"] <= r["Bc"] < r["Ir"]
            assert 0 <= r["Bim"] <= r["Bi"] < r["Ir"]
            if r["case"] in ("b1024-0", "empty1024"):
                assert [r[k] for k in ("requests", "bytes", "Ir", "Bc", "Bi")] == [
                    48, 133720, 200600, 157320, 304]
                print(build, arm, r["case"], loop[0].split(":")[0], r["Bcm"], r["Bim"])
    assert len(binaries) == 4 and len(peers) == 1


def pilots():
    sizes = dict(list(SIZES.items())[:4])
    for name in ("count", "fold"):
        runs = timing.read(HERE/name, sizes)
        for case in sizes:
            group = [r for r in runs if r["case"] == case]
            print(name, case, *(f"{median(r[k][0]/r['fast'][0] for r in group):.3f}"
                                for k in ("base", "again", "upb")))


if __name__ == "__main__":
    profiles()
    pilots()
