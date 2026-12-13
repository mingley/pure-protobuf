"""Build both bulk decoders into the same diagnostic consumer."""
from pathlib import Path
import sys

base, trial = (Path(arg).read_text() for arg in sys.argv[1:])
start = base.index("/// Read the first `width` seven-bit")
common = "/// Decode complete packed varints"
tail = "/// Validate the single varint"
if trial[:start] != base[:start] or trial[trial.index(tail):] != base[base.index(tail):]:
    raise ValueError("the change must stay inside the packed decoder")


def branch(wire, label):
    section = wire[start:wire.index(tail)]
    return section.replace("pub(crate) fn bulk_decode_varints", "fn bulk_decode_" + label).replace(
        "decode_wide_pair", "decode_wide_pair_" + label)


signature = base[base.index(common):base.index("    let n = buf.len();", base.index(common))]
dispatch = """
    static TRIAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *TRIAL.get_or_init(|| match std::env::var("PK04R").unwrap().as_str() {
        "base" => false,
        "trial" => true,
        _ => panic!("expected PK04R=base or trial"),
    }) {
        bulk_decode_trial(buf, i, out, conv)
    } else {
        bulk_decode_base(buf, i, out, conv)
    }
}
"""
print(base[:start] + branch(base, "base") + branch(trial, "trial")
      + signature.replace("mut i:", "i:") + dispatch + base[base.index(tail):], end="")
