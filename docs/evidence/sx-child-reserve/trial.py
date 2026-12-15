"""Patch only an extracted copy made by the adjacent build script."""
from pathlib import Path
import sys

if Path(".git").exists() or not Path("../tools/build.sh").is_file():
    sys.exit("run build.sh against a fresh scratch directory")

p = Path("src/repeated.rs")
s = p.read_text()
key = "    pub fn reserve(&mut self, additional: usize) {"
assert s.count(key) == 1
p.write_text(s.replace(key, """    /// Scratch experiment. The first three complete frames precede `look`.
    #[doc(hidden)]
    #[inline]
    pub fn reserve_short_children(&mut self, hint: usize, mut look: &[u8], tag: &[u8]) {
        debug_assert!((5..=8).contains(&hint));
        if self.0.is_none() {
            let mut remaining = hint - 2;
            while let Some((&n, tail)) = look.strip_prefix(tag).and_then(|b| b.split_first()) {
                if n >= 128 || tail.len() < n as usize {
                    break;
                }
                remaining -= 1;
                if remaining == 0 {
                    self.reserve(hint * 2);
                    return;
                }
                look = &tail[n as usize..];
            }
        }
        self.reserve(hint);
    }

""" + key))

p = Path("src/codegen/parse.rs")
s = p.read_text()
key = "                        let ends_here = if *first < 128 {{"
assert s.count(key) == 1
p.write_text(s.replace(key, """                        if hint <= 8 {{
                            {st}.reserve_short_children(hint, look, &[{pattern}]);
                            break;
                        }}
""" + key))
