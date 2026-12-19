"""Use the existing isolated queue allocator harness on two indexed implementations."""
import runpy
import subprocess
import sys
from pathlib import Path

here = Path(sys.argv[1]).resolve()
out = Path(sys.argv[2]).resolve()
counts = runpy.run_path(str(here / "run.py"))["SOURCE"]
for arm, rev in zip(("before", "reuse"), sys.argv[3:], strict=True):
    body = (Path(rev) / counts).read_text()
    root = out / arm
    (root / "src").mkdir(parents=True)
    prefix = body[body.index("/// A replacement"):body.index("    /// Acting as a client")]
    prefix = prefix.replace("#[derive(Debug)]\npub(super) struct Counts",
                            "#[derive(Debug, Default)]\npub(super) struct Counts")
    start = body.index("    pub fn wait_send_capacity(")
    register = body[start:body.index("    pub fn mark_send_capacity_change(", start)]
    # Exclude the partial-release methods. This measures registration and full drain only.
    register = register.split("    // Only the driver can offer a turn.")[0]
    start = body.index("    pub fn mark_send_capacity_change(")
    drain = body[start:body.index("    /// Increments the number", start)]
    code = prefix + "}\nimpl Counts {\n" + register + drain + """
    fn park(&mut self, cx: &Context<'_>, slot: &mut Option<Admission>) {
        if slot.as_ref().is_some_and(|w| w.will_wake(cx.waker())) { return; }
        drop(self.wait_send_capacity(cx.waker().clone(), slot));
    }
}
"""
    (root / "src/queue.rs").write_text(code)
    (root / "Cargo.toml").write_text(
        '[package]\nname = "admission"\nversion = "0.1.0"\nedition = "2024"\n'
        '[dependencies]\nslab = "=0.4.12"\n[workspace]\n')
    (root / "src/main.rs").write_text("fn main() {}\n")
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=root, check=True)
subprocess.run([sys.executable, "-B", here / "memory.py", out], check=True)
