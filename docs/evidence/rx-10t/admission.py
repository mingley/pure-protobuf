"""RX-10t. Keep RX-10s timing launches and trace every admission on the client."""
import argparse
from pathlib import Path
import sys
from unittest.mock import patch

sys.path.insert(0, "docs/evidence/rx-10s")
import fixed
sys.path.pop(0)

original_commands = fixed.commands
original_config = fixed.config


def commands(job, writes):
    fixed.require(not writes, "no socket probe")
    n, rate, peer, (server, client) = original_commands(job, False)
    return n, rate, peer, [server, [*client, f"--trace-offers={n}"]]


def config(stock, probe):
    fixed.require(probe is None, "no socket probe")
    return dict(original_config(stock, None), mode="offers")


def capture(stock, output, rebuild=False):
    # Only change the opt-in flag and file label in this process. Use the
    # same pin checks, CPU placement, schedule, server and launch code.
    with patch.object(fixed, "commands", commands), patch.object(fixed, "config", config):
        fixed.capture(stock, None, output, rebuild)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("stock", type=Path)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--rebuild", action="store_true", help="record a local release build's hash")
    a = p.parse_args()
    capture(a.stock.resolve(), a.output, a.rebuild)
