"""Collect the wire decisions from the four consumers built by typed.py."""
import csv
from pathlib import Path
import subprocess
import sys

with (Path(__file__).resolve().parent.parent / "results.csv").open() as source:
    cases = list(csv.DictReader(source))
inputs = "".join(f"{row['message']} {row['wire_hex']}\n" for row in cases)
fields = ["message", "case", "input", "wire_hex", "google", "stock", "candidate", "direct_c"]
for arm in fields[4:]:
    name = "prototype" if arm == "candidate" else arm
    exe = "results/c-fixture" if arm == "direct_c" else "target/debug/typed-utf8-" + name
    output = subprocess.check_output([exe], input=inputs, text=True)
    for row, decision in zip(cases, output.splitlines(), strict=True):
        row[arm] = decision
writer = csv.DictWriter(sys.stdout, fieldnames=fields, extrasaction="ignore", lineterminator="\n")
writer.writeheader()
writer.writerows(cases)
