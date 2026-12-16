"""Regenerate the six measured loop variants from the actual fixed-width writer."""
from pathlib import Path
import sys

from cases import packed

out = Path(sys.argv[1])
encoder = (out / "arm/src/runtime/encode.rs").read_text()
for count in (1, 2, 3, 7, 8, 15, 16, 17, 127, 128, 129, 255, 256, 257, 2047, 2048):
    (out / "data" / f"f3-{count}").write_bytes(packed(3, count))


def between(begin, end):
    return encoder[encoder.index(begin):encoder.index(end)]


baseline = (
    between("fn delimited_len(", "fn fixed_packing(")
    + between("fn slot_u32(", "fn slot_i32(")
    + between("macro_rules! fixed_words", "fn encode_packed(")
)


def emit(name, helper):
    (out / (name + ".rs")).write_text(baseline + helper)


chain = Path(__file__).with_name("pairs.rs").read_text().rstrip() + "\n\n"
emit("chain", chain)
tail = chain.replace(
    "out.extend(blocks.chain(tail.iter().flat_map(|&item| slot_u64(item).to_le_bytes())));",
    """out.extend(blocks);
    if let [last] = tail {
        out.extend_from_slice(&slot_u64(*last).to_le_bytes());
    }""",
)
emit("tail", tail)
prefix = tail[:tail.index("    let pairs =")]
body = tail[tail.index("        let (lo, hi)"):tail.index("    out.extend(blocks);")]
suffix = tail[tail.index("    if let [last]"):]
index = prefix + """    let count = items.len() / 2;
    let blocks = (0..count).flat_map(|idx| {
        let a = items[idx * 2];
        let b = items[idx * 2 + 1];
""" + body + "    out.extend(blocks);\n" + suffix.replace(" = tail {", " = &items[count * 2..] {")
emit("index", index)
word = "(u128::from(lo) | (u128::from(hi) << 64)).to_le_bytes()"
array = index.replace(word, "[lo.to_le_bytes(), hi.to_le_bytes()]")
emit("array", array.replace("out.extend(blocks);", "out.extend(blocks.flatten());"))
chunks = tail[:tail.index("    let blocks =")] + """    for pair in pairs {
        let &[a, b] = pair.first_chunk::<2>().expect("pair has two slots");
""" + body[:body.index(word)] + f"out.extend_from_slice(&{word});\n    }}\n" + suffix
emit("chunks", chunks)
emit("single", tail[:tail.index("    #[cold]")] + """    for v in items {
        let word = match *v { FieldKind::U64(x) => x, _ => slot_u64(*v) };
        out.extend_from_slice(&word.to_le_bytes());
    }
}
""")
