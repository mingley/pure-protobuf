"""Summarize incremental server allocator requests over 96 vs 32 completed calls."""

import collections
import gzip
import json
from pathlib import Path

root = Path(__file__).resolve().parent
for block in ("left", "right"):
    record = json.loads(gzip.decompress((root / f"{block}.json.gz").read_bytes()))
    pairs = collections.defaultdict(dict)
    for cell in record["cells"]:
        assert cell["qover"] == 0 and cell["complete"] == cell["n"] and cell["warm"] == 8
        site = []
        for size, stack, entries in cell["hist"]:
            symbols = [record["syms"][str(pc)] for pc in stack]
            if (any("insert_connect_info" in sym for sym in symbols)
                    and any(">::map::<" in sym for sym in symbols)):
                assert size in (32, 64, 148)
                site.append((size, entries))
        assert cell["allocs"] == sum(entries for _, _, entries in cell["hist"])
        assert cell["bytes"] == sum(size * entries for size, _, entries in cell["hist"])
        pairs[cell["req"], cell["resp"], cell["transport"]][cell["n"]] = (
            cell["allocs"], cell["bytes"], sum(n for _, n in site), sum(size * n for size, n in site)
        )
    assert len(pairs) == 8
    print("block req resp server allocator-entries/RPC requested-B/RPC map-entries/RPC map-B/RPC")
    for key, counts in sorted(pairs.items()):
        assert set(counts) == {32, 96}
        deltas = [(hi - lo) / 64 for lo, hi in zip(counts[32], counts[96])]
        expected = [3, 244] if key[-1] == "native" else [0, 0]
        assert deltas[-2:] == expected
        print(block, *key, *(f"{n:.2f}" for n in deltas))

for version in ("before", "after"):
    rows = [line.split() for line in (root / f"map-{version}.txt").read_text().splitlines()]
    assert len(rows) == 6
    for mode, calls, entries, size in rows:
        assert int(calls) == 1024
        charges = mode in ("read", "split") or (mode == "unread" and version == "before")
        assert (int(entries), int(size)) == ((3072, 249856) if charges else (0, 0))

tcp = json.loads((root / "public-tcp.json").read_bytes())
assert len(tcp["cells"]) == 8
for mode in ("unread", "read"):
    for variant in ("before", "after"):
        small, big = sorted((r for r in tcp["cells"] if r["mode"] == mode and r["variant"] == variant),
                            key=lambda r: r["calls"])
        assert [small["calls"], big["calls"]] == [32, 96]
        assert all(r["completed"] == r["calls"] and r["warm"] == 8 and r["overflows"] == 0
                   for r in (small, big))
        assert big["mapper"] == ([104, 312, 25376] if variant == "before" else [104, 0, 0])
        counts = [(large - little) / 64 for little, large in zip(small["whole"], big["whole"])]
        print("TCP", mode, variant, "whole-server entries and requested bytes per added RPC",
              *(f"{n:.2f}" for n in counts))
