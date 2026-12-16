"""Reuse the previous generated setter matrix and add constant ranges."""
from pathlib import Path
import sys

helpers = Path(__file__).resolve().parent.parent / "packed-construction-20261211"
sys.path.insert(0, str(helpers))
import measure

measure.CASES = {"constset16": 300000, "constset256": 100000, **measure.CASES}
