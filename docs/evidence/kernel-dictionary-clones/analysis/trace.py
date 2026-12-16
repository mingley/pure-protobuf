"""Replay the 80f64fe dictionary decisions for 1,024 eight-byte values, from repo root."""
from collections import Counter
from hashlib import sha256, shake_256
from pathlib import Path
from runpy import run_path

E = Path("docs/evidence")
STUDY = E / "kernel-payload-lifetime"
DRIVER = run_path(str(E / "kernel-byte-payloads/controls.py"))
CASES = {name: values for name, _, _, values in DRIVER["messages"]()}
BANK = CASES["unique1024"]
N, SAMPLE, BLOCK = 1024, 64, 8


def bucket(v):
    # decode.rs::reuse_byte_slots. The tag and length are constant within each run.
    def rot(x, n):
        return ((x << n) | (x >> (8 - n))) & 255
    return v[0] ^ rot(v[-2], 3) ^ rot(v[-1], 5)


def reuse(values, key):
    # Last sample entry wins. Commit only complete blocks before the first miss.
    sample = {key(v): i for i, v in enumerate(values[:SAMPLE])}
    refs = list(range(N))
    for start in range(SAMPLE, N, BLOCK):
        group = []
        for i in range(start, start + BLOCK):
            candidate = sample.get(key(values[i]), 0)
            if values[i] != values[candidate]:
                return refs, i
            group.append(candidate)
        refs[start:start + BLOCK] = group
    return refs, N


def blocks(refs):
    # Six fixed allocations. A pinned block and eight payloads cost 200 + 64 B.
    count, tail = divmod(len(set(refs)), BLOCK)
    if tail:
        raise ValueError("incomplete block")
    return 6 + 9 * count, 16715 + 264 * count


def clone(values, refs, key=lambda p: p):
    # layout.rs::clone_byte_items compares header identity. A token is local
    # to one generation. If slot 64 is independent, select the long run path.
    if refs[SAMPLE] in refs[:SAMPLE]:
        copy, miss = reuse(refs, key)
        return copy, miss, blocks(copy)

    def clustered(start):
        return sum(values[i] == values[i - 1] for i in range(start + 1, start + BLOCK)) >= 3

    copy = list(range(N))
    if clustered(0) and clustered(N // 2):
        for i in range(1, N):
            if i != SAMPLE and values[i] == values[i - 1]:
                copy[i] = copy[i - 1]
    count = len(set(copy))
    return copy, None, (8 + count, 16715 + 200 + 32 * count)


def checked_inputs():
    path = Path("extras/fast.heap")
    raw = (STUDY / "first/clone" / path).read_bytes()
    if sha256(raw).hexdigest() != "a74fe14966573b3919e332e52c96f4597bcb4ee6168090ad2340fb1d54d330b5":
        raise ValueError("unexpected 80f64fe heap")
    for phase in ("first", "repeat"):
        for op in ("parse", "clone"):
            if (STUDY / phase / op / path).read_bytes() != raw:
                raise ValueError((phase, op))
    rows = {k: list(map(int, row)) for k, *row in map(str.split, raw.decode().splitlines())}
    if rows["empty1024"][7:9] != [6, 16715]:
        raise ValueError("unexpected fixed cost")
    for name in ("draw4", "draw16", "draw32", "labels16", "same1024", "pairs1024", "unique1024"):
        values = CASES[name]
        if len(values) != N or any(len(v) != 8 for v in values):
            raise ValueError(name)
        refs, miss = reuse(values, bucket)
        copy, stop, costs = clone(values, refs)
        second, _, again = clone(values, copy)
        calls, size = blocks(refs)
        # Parse grows the slot vector from 8 to 1,024 in seven doublings.
        if [calls + 7, size + 16256, *costs] != rows[name][:2] + rows[name][7:9]:
            raise ValueError((name, "request count or bytes"))
        if costs != again or any(values[i] != values[p] for r in (refs, copy, second)
                                 for i, p in enumerate(r)):
            raise ValueError((name, "reclone or identity"))
        yield name, values, refs, miss, stop, calls + 7, costs[0]


def report():
    print("## Replay of the archived fixtures\n")
    print("| Case | Sample IDs | Buckets | First parse miss | Aliased slots | First clone miss | Parse requests | Clone requests |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for name, values, refs, miss, stop, parse, copy in checked_inputs():
        sample = values[:SAMPLE]
        fail = "none" if miss == N else f"{miss} (ID {BANK.index(values[miss])})"
        end = "run" if stop is None else "none" if stop == N else stop
        print(f"| {name} | {len(set(sample))} | {len(set(map(bucket, sample)))} | "
              f"{fail} | {N-len(set(refs))} | {end} | {parse:,} | {copy:,} |")

    draw = CASES["draw32"]
    table = {bucket(v): i for i, v in enumerate(draw[:SAMPLE])}
    print("\nThe draw32 sample omits these IDs. Only the first miss is reached.\n")
    print("| ID | First slot | Bucket | Candidate ID | Sample slot |")
    print("| ---: | ---: | ---: | ---: | ---: |")
    for value in dict.fromkeys(draw):
        if value not in draw[:SAMPLE]:
            i = table[bucket(value)]
            print(f"| {BANK.index(value)} | {draw.index(value)} | {bucket(value)} | "
                  f"{BANK.index(draw[i])} | {i} |")

    print("\n## First parse failure across 64 synthetic seeds\n")
    print("| IDs | Sample | Unseen | Displaced | No miss | No aliases |")
    print("| ---: | --- | ---: | ---: | ---: | ---: |")
    for n in (8, 16, 32, 64):
        for full in (False, True):
            counts = Counter()
            for seed in range(64):
                draws = shake_256(b"UK-07ad" + bytes([seed])).digest(N)
                values = [BANK[x % n] for x in draws]
                if full:
                    values[:SAMPLE] = BANK[:n] * (SAMPLE // n)
                refs, miss = reuse(values, bucket)
                counts["ok" if miss == N else "lost" if values[miss] in values[:SAMPLE] else "new"] += 1
                counts["zero"] += len(set(refs)) == N
            print(f"| {n} | {'covered' if full else 'random'} | {counts['new']} | "
                  f"{counts['lost']} | {counts['ok']} | {counts['zero']} |")

    print("\n## Placement and identity controls on draw16\n")
    print("| Change | Clone 1 requests | Clone 2 requests |")
    print("| --- | ---: | ---: |")
    for change, index in (("Wire", 64), ("Wire", 71), ("Wire", 72), ("Replace", 64),
                          ("Replace", 68), ("Collision", None)):
        values = CASES["draw16"].copy()
        if change == "Wire":
            values[index] = BANK[16]
        refs, _ = reuse(values, bucket)
        if change == "Replace":
            refs[index] = N  # same bytes, new source header
        # Two blocks separated by 256 alignment units have the same eight keys.
        def key(p):
            return p - 24 if change == "Collision" and 56 <= p < 64 else p
        copy, _, first = clone(values, refs, key)
        _, _, second = clone(values, copy)
        label = f"{change} slot {index}" if index is not None else "Colliding header blocks"
        print(f"| {label} | {first[0]:,} | {second[0]:,} |")


if __name__ == "__main__":
    report()
