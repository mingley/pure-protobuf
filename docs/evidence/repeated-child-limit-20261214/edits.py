"""Extend the PK-04bl fixture with one append followed by one merge."""
from pathlib import Path

path = Path("src/tests/proof/codec_benchmark/src/bin/field.rs")
text = path.read_text()
for old, new, count in (
    ('"append" | "merge" =>', '"append" | "merge" | "both" =>', 1),
    ('let mut edited = parse();',
     'if op == "both" { check.merge(extra.clone()).unwrap(); }\n            let mut edited = parse();', 1),
    ('if op == "append" {', 'if op != "merge" {', 2),
    ('} else if shared {', '}\n                if op == "append" { return; }\n                if shared {', 2),
):
    assert text.count(old) == count, old
    text = text.replace(old, new)
path.write_text(text)
