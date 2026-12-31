import importlib.util
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("ci_test_shard", ROOT / "scripts/ci-test-shard.py")
shard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(shard)


class ShardCoverage(unittest.TestCase):
    def setUp(self):
        self.tests = shard.workspace_tests()
        self.commands = {name: shard.commands(name, self.tests) for name in shard.SHARDS}

    def test_each_test_target_runs_in_exactly_one_shard(self):
        ran = [command[i + 1] for commands in self.commands.values() for command in commands
               for i, arg in enumerate(command) if arg == "--test"]
        self.assertEqual(sorted(ran), sorted({n for names in self.tests.values() for n in names}))

    def test_other_targets_are_covered(self):
        targets, doctests = self.commands["rest-core"]
        self.assertLessEqual({"--lib", "--bins", "--examples"}, set(targets))
        self.assertIn("--doc", doctests)

    def test_every_command_keeps_the_workspace_features(self):
        for commands in self.commands.values():
            for command in commands:
                self.assertIn("--workspace", command)
                self.assertFalse({"-p", "--package", "--exclude"} & set(command))

    def test_a_renamed_slow_test_is_an_error(self):
        renamed = {**self.tests, "pbrs": [n for n in self.tests["pbrs"] if n != "onboarding"]}
        with self.assertRaisesRegex(SystemExit, "onboarding"):
            shard.commands("rest-core", renamed)

    def test_ci_runs_every_shard(self):
        source = (ROOT / ".github/workflows/ci.yml").read_text()
        matrix = re.search(r"^        shard: \[(.*)\]$", source, re.MULTILINE)
        self.assertIsNotNone(matrix)
        self.assertEqual([name.strip() for name in matrix[1].split(",")], shard.SHARDS)
        self.assertIn("run: python3 scripts/ci-test-shard.py ${{ matrix.shard }}\n", source)


if __name__ == "__main__":
    unittest.main()
