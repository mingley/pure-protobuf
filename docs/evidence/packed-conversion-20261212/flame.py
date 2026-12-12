"""Draw inclusive instruction counts for stacks containing the proof caller."""
from collections import Counter
from html import escape
from pathlib import Path
import sys


def frames_for(profile):
    frames = Counter()
    stack = ()
    edge = False
    main = "pbrs_codec_proof::main"
    for line in profile.read_text().splitlines():
        if line.startswith("fn="):
            labels = line[3:].split("'")
            stack = tuple(reversed(labels[:labels.index(main) + 1])) if main in labels else ()
        elif line.startswith("calls="):
            # Skip the next inclusive cost. The callee's self cost is already counted.
            edge = True
        elif line[:1].isdigit():
            if not edge:
                for depth in range(1, len(stack) + 1):
                    frames[stack[:depth]] += int(line.split()[1])
            edge = False
    return frames


def draw(profile):
    frames = frames_for(profile)
    total = frames[("pbrs_codec_proof::main",)]
    if total <= 0:
        raise ValueError("missing caller stacks")
    out = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="360">'
        '<text x="10" y="18">Callgrind Ir, fresh packed setter and first write, 16 words, '
        f'reused output, 4096 iterations and warm-up, {escape(profile.name)}, up to 12 callers visible</text>'
    ]

    def layer(path, x):
        for child in sorted(c for c in frames if c[:-1] == path):
            cost = frames[child]
            width = 1200 * cost / total
            y = 358 - 22 * len(child)
            if width > 0.5:
                label = escape(child[-1][:max(0, int(width / 7) - 1)])
                out.append(
                    f'<g><title>{escape(child[-1])} {cost}</title>'
                    f'<rect x="{x}" y="{y}" width="{width}" height="21" '
                    f'fill="rgb(255,{130 + cost % 110},80)" stroke="white"/>'
                    f'<text font-size="11" x="{x + 2}" y="{y + 14}">{label}</text></g>'
                )
                layer(child, x)
            x += width

    layer((), 0)
    profile.with_suffix(".svg").write_text("\n".join(out + ["</svg>"]) + "\n")


if __name__ == "__main__":
    draw(Path(sys.argv[1]))
