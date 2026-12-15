"""Inspect codegen-independent lengths of SX Large.Record.counts."""
from collections import Counter
from hashlib import sha256
import os
from pathlib import Path


def var(buf, i):
    v = 0
    for shift in range(0, 70, 7):
        b = buf[i]
        i += 1
        v |= (b & 127) << shift
        if b < 128:
            return v, i
    raise ValueError("long varint")


def fields(buf):
    end = 0
    while end < len(buf):
        tag, i = var(buf, end)
        field, kind = divmod(tag, 8)
        assert field > 0
        if kind == 2:
            n, i = var(buf, i)
            end = i + n
        elif kind == 0:
            _, end = var(buf, i)
        else:
            end = i + {1: 8, 5: 4}[kind]
        assert end <= len(buf)
        yield field, kind, buf[i:end]


def widths(buf):
    out = []
    i = 0
    while i < len(buf):
        value, j = var(buf, i)
        assert 0 <= value < 2**32
        out.append(j - i)
        i = j
    return out


buf = (Path(os.environ["SX_GRPC_DIR"]) / "codec/data/large.pb").read_bytes()
assert sha256(buf).hexdigest() == Path("bench/sx/fixtures.sha256").read_text().split()[0]
records = [b for n, k, b in fields(buf) if (n, k) == (2, 2)]
nums, lengths, packed, final = Counter(), Counter(), Counter(), Counter()
short = []
notes = Counter()
for record in records:
    rows = list(fields(record))
    [(_, k, b)] = [row for row in rows if row[0] == 5]
    assert k == 2
    w = widths(b)
    nums[len(w)] += 1
    lengths[len(b)] += 1
    packed.update(w)
    final[rows[-1][0] == 5] += 1
    [(name, name_bytes), (note, note_bytes)] = [(n, v) for n, k, v in rows if n in (2, 8)]
    assert name == 2 and len(name_bytes) == 11 and note == 8 and rows[-1][0] == note
    notes[len(note_bytes)] += 1
    if len(note_bytes) <= 26:
        short.append(len(record))
assert len(records) == 1000 and sum(packed.values()) == 6000
for label, c in (("values", nums), ("payload bytes", lengths),
                 ("varint widths", packed), ("counts last", final)):
    print(label, dict(sorted(c.items())))
print("counts payload total", sum(k*v for k, v in lengths.items()))
print("notes range", min(notes), max(notes))
print("notes up to 26 bytes", len(short), "record bytes", sum(short))
print("remaining record bytes", sum(map(len, records)) - sum(short))
