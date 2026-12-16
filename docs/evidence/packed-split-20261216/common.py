"""Reuse the previous generated setter matrix and add constant ranges."""
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path

source = Path(__file__).resolve().parent.parent / "packed-construction-20261211/measure.py"
spec = spec_from_file_location("packed_measure", source)
measure = module_from_spec(spec)
spec.loader.exec_module(measure)
measure.CASES = {"constset16": 300000, "constset256": 100000, **measure.CASES}
