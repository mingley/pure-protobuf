"""Cross-check per-stage requests against independent generated full-read batches."""
import csv
import gzip
from pathlib import Path

HERE = Path(__file__).resolve().parent
PEERS = ("pbrs", "prost")
MODES = ("slice", "shared", "slice-extra", "shared-extra")
SIZES = (0, 1, 4, 9, 15, 16, 17)


def stages(build):
    data = {}
    with (HERE / f"{build}-stages.csv").open() as source:
        for peer, mode, size, *fields in list(csv.reader(source))[1:]:
            key = peer, mode, int(size)
            values = tuple(map(int, fields))
            if key in data or len(values) != 8 or min(values) < 0 or any(values[4:]):
                raise ValueError((build, key, values))
            data[key] = values[:4]
    if data.keys() != {(p, m, n) for p in PEERS for m in MODES for n in SIZES}:
        raise ValueError(f"missing or unexpected inputs in {build}")
    return data


def check_batches(base, trial):
    expected = {
        (variant, peer, f"readones{n}", str(block)): (pc + fc, pb + fb)
        for variant, data in (("base", base), ("new", trial))
        for (peer, mode, n), (pc, pb, fc, fb) in data.items()
        if mode == "slice" and n
        for block in (0, 1)
    }
    cases = {key[2] for key in expected}
    with gzip.open(HERE / "generated" / "paired.csv.gz", "rt") as source:
        for row in csv.DictReader(source):
            if row["mode"] != "alloc" or row["case"] not in cases:
                continue
            key = row["variant"], row["peer"], row["case"], row["block"]
            total = tuple(int(row[k]) for k in ("calls", "bytes"))
            iters = int(row["iters"])
            if iters <= 0 or key not in expected or total != tuple(x * iters for x in expected.pop(key)):
                raise ValueError(f"batch and individual reads disagree for {key}")
    if expected:
        raise ValueError(f"missing batches {expected.keys()}")


if __name__ == "__main__":
    old, new = stages("base"), stages("trial")
    single = stages("single/trial")
    check_batches(old, new)
    print("Packed slice in a single occurrence, requests / bytes")
    print("IDs   current parse   trial parse    first read    Prost parse")
    for key, (pc, pb, fc, fb) in old.items():
        peer, mode, n = key
        if mode in ("slice", "shared") and n == 0 and any(old[key]):
            raise ValueError(f"empty input allocated for {key}")
        if single[key] != (new[key] if n == 1 else old[key]):
            raise ValueError(f"unexpected single-byte result for {key}")
        if peer == "pbrs" and mode == "slice" and 0 < n <= 16:
            if new[key] != (pc - 1, old["pbrs", "shared", n][1], fc, fb):
                raise ValueError(f"unexpected allocation change for {key}")
        elif new[key] != old[key]:
            raise ValueError(f"unexpected change for {key}")
        if peer == "pbrs" and mode == "slice":
            nc, nb = new[key][:2]
            oc, ob = old["prost", mode, n][:2]
            print(f"{n:3}   {pc:2} / {pb:<5}      {nc} / {nb:<5}     {fc} / {fb:<5}     {oc} / {ob}")
