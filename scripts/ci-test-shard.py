#!/usr/bin/env python3
"""Run one shard of `cargo test --workspace`; the shards together cover all of it.

Only the slow targets are listed. Every other target, including any added
later, runs in the `rest` shards, so a new test cannot be left out by accident.
"""
import argparse
import json
import subprocess
import sys

# Tests that spend minutes building separate consumer packages.
SLOW = {
    "consumers-onboarding": ["onboarding"],
    "consumers-build": ["package_consumer", "pbrs_build", "plugin"],
}
CORE = "pbrs"
SHARDS = [*SLOW, "rest-core", "rest-grpc"]


def workspace_tests():
    """Map each workspace package to the names of its integration tests."""
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"]))
    return {package["name"]: sorted(target["name"] for target in package["targets"]
                                    if "test" in target["kind"])
            for package in metadata["packages"]}


def commands(shard, tests):
    """Return the cargo commands for one shard."""
    slow = {name for names in SLOW.values() for name in names}
    missing = slow - set(tests[CORE])
    if missing:
        raise SystemExit(f"slow tests no longer exist: {sorted(missing)}")
    test = ["cargo", "test", "--locked", "--no-fail-fast"]
    if shard in SLOW:
        return [test + ["-p", CORE] + [arg for name in SLOW[shard] for arg in ("--test", name)]]
    if shard == "rest-core":
        names = [name for name in tests[CORE] if name not in slow]
        # Naming targets turns off the default selection, which also builds
        # examples and runs doctests.
        return [test + ["-p", CORE, "--lib", "--bins", "--examples"]
                + [arg for name in names for arg in ("--test", name)],
                test + ["-p", CORE, "--doc"]]
    return [test + ["--workspace", "--exclude", CORE]]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shard", choices=SHARDS)
    status = 0
    for command in commands(parser.parse_args().shard, workspace_tests()):
        print("+", " ".join(command), flush=True)
        status = subprocess.run(command).returncode or status
    sys.exit(status)


if __name__ == "__main__":
    main()
