#!/usr/bin/env python3
"""Run one shard of `cargo test --workspace`; the shards together cover all of it.

Only the slow targets are listed. Every other target, including any added
later, runs in the `rest` shards, so a new test cannot be left out by accident.
"""
import argparse
import json
import subprocess
import sys

CORE = "pbrs"
# Tests that each take about a minute or more, mostly building other packages.
SLOW = {
    "consumers-onboarding": ["onboarding"],
    "consumers-build": ["package_consumer", "pbrs_build", "plugin"],
    "slow-grpc": ["caller_rustls", "compat_fixtures", "lifecycle", "prost_fixtures"],
}
SHARDS = [*SLOW, "rest-core", "rest-grpc"]


def workspace_tests():
    """Map each workspace package to the names of its integration tests."""
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"]))
    return {package["name"]: sorted(target["name"] for target in package["targets"]
                                    if "test" in target["kind"])
            for package in metadata["packages"]}


def commands(shard, tests):
    """Return the cargo commands for one shard.

    Every command selects the whole workspace and filters by target name. With
    `-p`, cargo leaves out features that only other members turn on, and tests
    behind those features disappear without a failure.
    """
    names = {name for package in tests.values() for name in package}
    slow = {name for shard_names in SLOW.values() for name in shard_names}
    if slow - names:
        raise SystemExit(f"slow tests no longer exist: {sorted(slow - names)}")
    core = set(tests[CORE]) - slow
    test = ["cargo", "test", "--locked", "--no-fail-fast", "--workspace"]

    def named(selected):
        return [arg for name in sorted(selected) for arg in ("--test", name)]

    if shard in SLOW:
        return [test + named(SLOW[shard])]
    if shard == "rest-core":
        # Naming targets turns off the default selection, which also builds
        # examples and runs doctests.
        return [test + ["--lib", "--bins", "--examples"] + named(core), test + ["--doc"]]
    return [test + named(names - slow - core)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shard", choices=SHARDS)
    parser.add_argument("--list", action="store_true", help="list the tests without running them")
    status = 0
    args = parser.parse_args()
    for command in commands(args.shard, workspace_tests()):
        command += ["--", "--list"] if args.list else []
        print("+", " ".join(command), flush=True)
        status = subprocess.run(command).returncode or status
    sys.exit(status)


if __name__ == "__main__":
    main()
