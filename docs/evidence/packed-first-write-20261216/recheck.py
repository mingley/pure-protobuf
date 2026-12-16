"""Longer noisy controls and fixed-width patterns from the PK-32e consumer."""
import subprocess
import sys
from pathlib import Path

import controls

MIX = {
    'short9': ('short',9,170000), 'short16': ('short',16,170000),
    'double16': ('double',16,120000), 'negative9': ('negative',9,70000),
    'negative16': ('negative',16,60000), 'nine16': ('nine',16,60000),
    'widths16': ('widths',16,70000), 'edge16': ('edge',16,80000),
    'emit16': ('emit',16,90000),
}
check = controls.check


def sample(case, arm, block):
    if case not in MIX:
        return check(case, arm, block)
    variant = "base" if arm == "same" else arm
    op, count, n = MIX[case]
    row = subprocess.check_output(["../mixed/" + variant + ".cpu", "pbrs", op, str(count), str(n)], text=True)
    cpu,wall,_,_ = row.strip().split(',')
    return [int(cpu)/n, int(wall)/n]


if __name__ == "__main__":
    controls.CASES = ("set16", "segments8", *MIX)
    if "--all" in sys.argv:
        controls.measure.CASES.update(first15=40000, read16=50000, append16=20000)
        controls.CASES += ("first15", "read16", "append16")
    controls.check = sample
    if "--capture" in sys.argv:
        controls.capture()
    controls.report()
