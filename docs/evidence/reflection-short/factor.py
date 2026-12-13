"""Cross the length and emission strategies from the two archived source files."""
from pathlib import Path
import sys

old, grouped = (Path(name).read_text() for name in sys.argv[1:])
start = "// A fixed-width group"
end = "type PackedWriter"
macro = "                $(FieldType::$kind => (\n"
writer = "                    |values, out|"
next_kind = "                ),)+\n"
assert old.count(macro) == grouped.count(macro) == 1
assert start not in old and grouped.count(start) == 1


def combine(sizer, emitter):
    # Keep the emit function and its closure together. Swap only the expression
    # that measures the field payload in the common packed_payload macro.
    begin = emitter.index(macro) + len(macro)
    finish = emitter.index(writer, begin)
    size_start = sizer.index(macro) + len(macro)
    size_end = sizer.index(writer, size_start)
    return emitter[:begin] + sizer[size_start:size_end] + emitter[finish:]


# Verify there are no changes outside the two components.
assert old[:old.index(end)] == grouped[:grouped.index(start)]
assert old[old.index(end):old.index(macro)] == grouped[grouped.index(end):grouped.index(macro)]
assert old[old.index(next_kind, old.index(macro)):] == grouped[grouped.index(next_kind, grouped.index(macro)):]
Path("size.rs").write_text(combine(grouped, old))
Path("emit.rs").write_text(combine(old, grouped))
