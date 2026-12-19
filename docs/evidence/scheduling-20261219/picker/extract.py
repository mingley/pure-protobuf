"""Run from the picker worktree. The final comparison reads the production source."""
from pathlib import Path
import hashlib, subprocess, sys
base = "7d65afde2f2a774a9d754d0404891ae4949841eb"
source = "pbrs-grpc/src/client/pool.rs"
dest = Path(__file__).resolve().parent
original = subprocess.check_output(["git", "show", f"{base}:{source}"], text=True)
def pick(s):
    return s[s.index("    pub(crate) fn pick(&self)"):s.index("    pub(crate) fn slot(&self,")]
def load(s):
    return s[s.index("pub(crate) struct SlotLoad {"):s.index("    fn start(self: &Arc<Self>, max_streams:")] + "}\n"
before = pick(original)
def variant(loop, key):
    header = before[:before.index("        let mut best = None;")]
    declarations = before[before.index("        let mut best = None;"):before.index("        for offset in 0..n {")]
    lookup = before[before.index("            let Some(load)"):before.index("            let (in_flight, max_streams)")]
    tail = before[before.index("            if in_flight < fallback_load"):]
    if key:
        declarations = """        let mut choice = start;
        let mut best = (true, usize::MAX);
"""
        tail = """            let rank = (in_flight >= max_streams, in_flight);
            if rank < best {
                choice = idx;
                best = rank;
            }
        }
        Ok(choice)
    }

"""
    scan = {
      "mod": """        for offset in 0..n {
            let idx = (start + offset) % n;
""" + lookup,
      "wrap": """        for offset in 0..n {
            let idx = start + offset;
            let idx = if idx >= n { idx - n } else { idx };
""" + lookup,
      "chain": """        for idx in (start..n).chain(0..start) {
""" + lookup,
      "iter": """        let loads = self.loads.iter().enumerate().take(n);
        for (idx, load) in loads.clone().skip(start).chain(loads.take(start)) {
""",
    }[loop]
    return header + declarations + scan + """            let (in_flight, max_streams) = load.snapshot();
            if in_flight == 0 {
                return Ok(idx);
            }
""" + tail
choices = {"before": before}
mode = sys.argv[1]
if mode == "pilot":
    for key in (False, True):
        for loop in (["mod"] if not key else []) + ["wrap", "chain", "iter"]:
            choices[("key" if key else "")+loop] = variant(loop, key)
elif mode == "final":
    newer = Path(source).read_text()
    assert load(newer) == load(original)
    choices["candidate"] = pick(newer)
else:
    raise ValueError(mode)
functions, table = [], []
for name, body in choices.items():
    (dest/f"{name}.txt").write_text(body)
    print(name, hashlib.sha256(body.encode()).hexdigest())
    functions.append("    #[inline(never)]\n" + body.replace("pub(crate) fn pick(", f"fn pick_{name}("))
    table.append(f'    ("{name}", ChannelInner::pick_{name}),')
code = (dest/"fixture.rs").read_text().replace("// LOAD", load(original))
code = code.replace("// PICK", "".join(functions)).replace("// CASES", "\n".join(table))
(dest/f"{mode}.rs").write_text(code)
