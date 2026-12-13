"""Count window choices on the pinned readrange256 workload."""
from collections import Counter


def trace():
    # Width selection in packed-wide-reads-20261211/inputs.patch. The generator
    # sets the high group explicitly, so no encoded value can be shorter.
    state = 42
    widths = []
    for _ in range(256):
        state = (state * 1664525 + 1013904223) & 0xffff_ffff
        widths.append(1 + (state >> 8) % 10)
    remaining = sum(widths)
    print(f"{remaining} payload bytes, width counts", sorted(Counter(widths).items()))
    offset = 0
    pairs, singles, after = Counter(), Counter(), Counter()
    while remaining >= 16:
        window = widths[offset:]
        first, second = window[:2]
        take = 1
        if first == 1:
            while take < min(16, len(window)) and window[take] == 1:
                take += 1
        elif window[:8] == [2] * 8:
            take = 8
        elif 5 <= first <= 9:
            if first + second <= 16 and second <= 9:
                take = 2
                pairs[first, second] += 1
            else:
                singles[first, second] += 1
            after[window[take] if take < len(window) else None] += 1
        offset += take
        remaining -= sum(window[:take])
    print("Rows by first width, columns by second width, successful pairs")
    for a in range(5, 10):
        print(a, *(pairs[a, b] for b in range(1, 11)))
    print("First only", sorted(singles.items()))
    print("Width after either path", sorted(after.items()))
    print("Scalar tail", widths[offset:])
    if (len(widths), sum(widths), pairs.total(), singles.total()) != (256, 1388, 74, 9):
        raise ValueError("width schedule changed")


if __name__ == "__main__":
    trace()
