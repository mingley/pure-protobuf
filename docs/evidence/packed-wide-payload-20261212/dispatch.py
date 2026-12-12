"""Instrument two Git trees in the temporary consumer, outside the checkout."""
from subprocess import check_output
import sys


def wire(tree):
    return check_output(["git", "show", tree + ":src/wire.rs"], text=True)


base, trial = map(wire, sys.argv[1:])
start = "/// Read the first `width` seven-bit"
new = "/// Pack eight little-endian"
common = "/// Decode complete packed varints"
tail = "/// Validate the single varint"
name = "bulk_decode_varints"
assert base[:base.index(start)] == trial[:trial.index(new)]


def branch(source, begin, suffix):
    section = source[source.index(begin):source.index(tail)]
    return section.replace("pub(crate) fn " + name, "fn " + name + suffix)


signature = base[base.index(common):base.index("    let n = buf.len();", base.index(common))]
dispatch = """
    static REUSE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *REUSE.get_or_init(|| match std::env::var("PK04O").unwrap().as_str() {
        "base" => false,
        "reuse" => true,
        _ => panic!("expected PK04O=base or reuse"),
    }) {
        bulk_decode_varints_reuse(buf, i, out, conv)
    } else {
        bulk_decode_varints_base(buf, i, out, conv)
    }
}
"""
print(base[:base.index(start)] + branch(base, start, "_base") + branch(trial, new, "_reuse")
      + signature.replace("mut i:", "i:") + dispatch + base[base.index(tail):], end="")
