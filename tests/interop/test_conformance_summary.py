"""Fail-closed protobuf binary/JSON and text conformance report contracts."""

import importlib.util
import json
import os
import shlex
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "conformance-report.py"
spec = importlib.util.spec_from_file_location("conformance_report", SCRIPT)
report = importlib.util.module_from_spec(spec)
spec.loader.exec_module(report)


def suite(status: str, success: int, unexpected: int = 0) -> str:
    return (
        f"CONFORMANCE SUITE {status}: {success} successes, 0 skipped, "
        f"0 expected failures, {unexpected} unexpected failures.\n"
    )


def both() -> str:
    return suite("PASSED", 5631) + suite("PASSED", 909)


class ConformanceReportTest(unittest.TestCase):
    def test_both_pinned_suites_are_required(self):
        parsed = report.parse_log(both())
        self.assertEqual(parsed["status"], "passed")
        self.assertEqual(parsed["successes"], 5631)
        self.assertEqual(parsed["text_successes"], 909)
        self.assertEqual(parsed["text_unexpected_failures"], 0)

        for incomplete in (
            suite("PASSED", 5631),
            both() + suite("PASSED", 909),
            suite("PASSED", 5630) + suite("PASSED", 909),
            suite("PASSED", 5631) + suite("FAILED", 908, unexpected=1),
        ):
            with self.subTest(incomplete=incomplete):
                self.assertEqual(report.parse_log(incomplete)["status"], "failed")

    def test_failed_first_suite_keeps_counts_when_runner_skips_text(self):
        parsed = report.parse_log(suite("FAILED", 5630, unexpected=1))
        self.assertEqual(parsed["status"], "failed")
        self.assertEqual(parsed["successes"], 5630)
        self.assertEqual(parsed["unexpected_failures"], 1)
        self.assertEqual(parsed["text_successes"], 0)

    def test_both_suite_errors_survive_when_the_driver_skips_cases(self):
        parsed = report.parse_log(both().replace("0 skipped", "1 skipped"))
        self.assertEqual(parsed["status"], "failed")
        self.assertIn("binary_json_suite", parsed["error"])
        self.assertIn("text_suite", parsed["error"])

    def test_three_passes_require_text_and_exact_counts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name, path in report.RUNS:
                log = root / path
                log.parent.mkdir(parents=True, exist_ok=True)
                log.write_text(both(), encoding="utf-8")
            summary = report.build_summary(
                root, "v35.1", "pinned-sha", "dirty-commit", "2026-09-23T00:00:00Z", "2023", True
            )
            self.assertTrue(summary["overall_passed"])
            self.assertEqual(summary["test_counts"]["required_text_run_1"], 909)
            self.assertEqual(summary["test_counts"]["required_text_run_2"], 909)
            self.assertEqual(summary["test_counts"]["recommended_text"], 909)
            self.assertTrue(summary["dirty_source"])

            (root / report.RUNS[2][1]).unlink()
            missing = report.build_summary(
                root, "v35.1", "pinned-sha", "head", "now", "2023", False
            )
            self.assertFalse(missing["overall_passed"])
            self.assertEqual(missing["runs"]["recommended"]["status"], "not_run")

    def test_unreviewed_pin_cannot_reuse_old_counts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for _, path in report.RUNS:
                log = root / path
                log.parent.mkdir(parents=True, exist_ok=True)
                log.write_text(both(), encoding="utf-8")
            result = report.build_summary(root, "v36.0", "new-sha", "head", "now", "2024", False)
            self.assertFalse(result["overall_passed"])
            self.assertIn("unreviewed conformance contract", result["validation_errors"][0])

    def test_cli_rejects_binary_only_success_report(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for _, path in report.RUNS:
                log = root / path
                log.parent.mkdir(parents=True, exist_ok=True)
                log.write_text(suite("PASSED", 5631), encoding="utf-8")
            result = subprocess.run(
                [sys.executable, str(SCRIPT), str(root), "v35.1", "sha", "head", "now", "2023", "0"],
                capture_output=True, text=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("expected 2 suite summaries", result.stderr)
            saved = json.loads((root / "summary.json").read_text())
            self.assertFalse(saved["overall_passed"])
            self.assertEqual(saved["test_counts"]["required_text_run_1"], 0)


@unittest.skipUnless(shutil.which("cargo") and shutil.which("rustc") and shutil.which("git"),
                     "requires Cargo, rustc, and Git")
class ConformanceExecutableTest(unittest.TestCase):
    """Real Cargo build with a small pinned-runner stand-in, without downloads."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="conformance fixture ")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        for directory in ("scripts", "vendor/google", "third_party/protobuf/conformance",
                          "target/conformance-build", "target/release", ".cargo", "src/bin"):
            (self.root / directory).mkdir(parents=True)
        scripts = SCRIPT.parent
        for filename in ("conformance.sh", "conformance-report.py"):
            shutil.copy2(scripts / filename, self.root / "scripts" / filename)
        self.executable("scripts/fetch-protobuf.sh", "#!/bin/sh\nexit 0\n")
        self.executable("target/conformance-build/protoc", "#!/bin/sh\necho fixture-protoc\n")
        self.executable("target/conformance-build/conformance_test_runner", """#!/usr/bin/env bash
set -eu
binary="${!#}"
printf '%s\\n' "$binary" >> fixture-runs
"$binary" >> fixture-output
""" + f"printf '%s' '{both()}'\n")
        self.executable("target/release/conformance", "#!/bin/sh\necho stale\n")
        (self.root / "vendor/google/PIN").write_text("v35.1\n")
        (self.root / "vendor/google/SHA").write_text("fixture-only\n")
        (self.root / "target/conformance-build/.pbrs-protobuf-pin").write_text("v35.1 fixture-only\n")
        (self.root / "Cargo.toml").write_text('[package]\nname="pbrs"\nversion="0.0.0"\nedition="2021"\n')
        (self.root / "src/bin/conformance.rs").write_text('fn main() { println!("current"); }\n')
        self.env = {**os.environ, "CARGO_NET_OFFLINE": "true", "CARGO_HOME": str(self.root / "cargo-home")}
        for name in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_TARGET", "CONFORMANCE_OUTPUT_DIR"):
            self.env.pop(name, None)
        self.host = next(line.removeprefix("host: ") for line in
                         subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
                         if line.startswith("host: "))
        (self.root / ".cargo/config.toml").write_text(
            f'[build]\ntarget-dir = "configured target"\ntarget = "{self.host}"\n')
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
        subprocess.run(["git", "add", "Cargo.toml", "src", "scripts"], cwd=self.root, check=True)
        subprocess.run(["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                        "-c", "commit.gpgSign=false", "commit", "-qm", "fixture"], cwd=self.root, check=True)

    def executable(self, path, content):
        path = self.root / path
        path.write_text(content)
        path.chmod(0o755)

    def qualify(self, *args):
        return subprocess.run(["bash", "scripts/conformance.sh", *args], cwd=self.root, env=self.env,
                              text=True, capture_output=True, timeout=30)

    def test_runner_receives_current_cargo_executable_for_config_and_env_targets(self):
        for target in ("configured target", "environment override"):
            with self.subTest(target=target):
                if target == "environment override":
                    self.env["CARGO_TARGET_DIR"] = str(self.root / target)
                (self.root / "fixture-output").write_text("")
                (self.root / "fixture-runs").write_text("")
                result = self.qualify()
                self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
                observed = (self.root / "fixture-output").read_text().splitlines()
                self.assertEqual(observed, ["current"] * 3)
                expected = self.root / target / self.host / "release/conformance"
                self.assertEqual((self.root / "fixture-runs").read_text().splitlines(), [str(expected)] * 3)

    def test_rust_out_uses_its_own_manifest_binary_and_results(self):
        result = self.qualify()
        self.assertEqual(result.returncode, 0, result.stderr)
        native = self.root / "target/conformance-out/summary.json"
        before = native.read_bytes()
        crate = self.root / "tests/rust_out_conformance"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            '[workspace]\n[package]\nname="conformance-rust-out"\nversion="0.0.0"\nedition="2021"\n'
            '[features]\nregistered-extensions=[]\nembedded-extensions=[]\nformats=["registered-extensions"]\n')
        (crate / "src/main.rs").write_text(
            'fn main() { println!("{}", if cfg!(feature="formats") { "formats" } '
            'else if cfg!(feature="embedded-extensions") { "embedded" } '
            'else if cfg!(feature="registered-extensions") { "registered" } else { "generated" }); }\n')
        subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=crate, env=self.env, check=True)
        self.env["CARGO_TARGET_DIR"] = str(self.root / "separate target")
        expected = ["current"] * 3
        self.assertEqual(json.loads(before)["testee"], "native")
        summaries = {native: before}
        for variant, marker in (("rust-out", "generated"), ("rust-out-registered", "registered"),
                                ("rust-out-embedded", "embedded"), ("rust-out-formats", "formats")):
            result = self.qualify("--testee", variant)
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            expected.extend([marker] * 3)
            self.assertEqual((self.root / "fixture-output").read_text().splitlines(), expected)
            summary = self.root / f"target/conformance-{variant}/summary.json"
            self.assertEqual(json.loads(summary.read_bytes())["testee"], variant)
            for path, saved in summaries.items():
                self.assertEqual(path.read_bytes(), saved)
            summaries[summary] = summary.read_bytes()

        # A missing generated testee must never fall back to the native one.
        runs = (self.root / "fixture-runs").read_bytes()
        (crate / "Cargo.toml").unlink()
        self.assertNotEqual(self.qualify("--testee", "rust-out").returncode, 0)
        self.assertEqual((self.root / "fixture-runs").read_bytes(), runs)
        stock = self.root / "target/conformance-rust-out/summary.json"
        self.assertFalse(json.loads(stock.read_bytes())["overall_passed"])
        self.assertEqual(native.read_bytes(), before)

    def test_invalid_testee_does_not_start_a_native_run(self):
        for args in [("--testee",), ("--testee", "other"), ("--testee", "rust-out", "extra"), ("--typo",)]:
            with self.subTest(args=args):
                self.assertEqual(self.qualify(*args).returncode, 2)
                self.assertFalse((self.root / "fixture-runs").exists())

    def test_failed_build_cannot_reuse_preceding_pass_logs(self):
        result = self.qualify()
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        before = (self.root / "fixture-runs").read_bytes()
        (self.root / "src/bin/conformance.rs").write_text('compile_error!("fixture build failed");\n')
        result = self.qualify()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("fixture build failed", result.stderr)
        self.assertEqual((self.root / "fixture-runs").read_bytes(), before)
        summary = json.loads((self.root / "target/conformance-out/summary.json").read_text())
        self.assertFalse(summary["overall_passed"])
        self.assertEqual([run["status"] for run in summary["runs"].values()], ["not_run"] * 3)

    def test_cached_google_source_must_match_the_pin_and_be_unmodified(self):
        # Use the real fetch script with an existing local Git checkout.
        tree = self.root / "third_party/protobuf"
        driver = tree / "conformance/conformance_rust.rs"
        driver.write_text("original")
        (tree / "version.json").write_text('{"protoc_version": "35.1"}')

        def git(*args):
            return subprocess.check_output(
                ["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                 "-c", "commit.gpgSign=false", *args], cwd=tree, text=True).strip()

        git("init", "-q")
        git("add", ".")
        git("commit", "-qm", "pinned")
        sha = git("rev-parse", "HEAD")
        (self.root / "vendor/google/SHA").write_text(sha + "\n")
        (self.root / "target/conformance-build/.pbrs-protobuf-pin").write_text(f"v35.1 {sha}\n")
        shutil.copy2(SCRIPT.parent / "fetch-protobuf.sh", self.root / "scripts/fetch-protobuf.sh")
        result = self.qualify()
        self.assertEqual(result.returncode, 0, result.stderr)
        runs = (self.root / "fixture-runs").read_bytes()

        driver.write_text("changed")
        for state in ("edited", "staged", "wrong commit"):
            if state == "staged":
                git("add", ".")
            elif state == "wrong commit":
                git("commit", "-qm", "some other revision")
            with self.subTest(state=state):
                result = self.qualify()
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertEqual(driver.read_text(), "changed")
                self.assertEqual((self.root / "fixture-runs").read_bytes(), runs)
                summary = json.loads((self.root / "target/conformance-out/summary.json").read_text())
                self.assertFalse(summary["overall_passed"])

    def test_failed_runner_setup_cannot_reuse_old_summary(self):
        result = self.qualify()
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        self.executable("scripts/fetch-protobuf.sh", "#!/bin/sh\nexit 17\n")
        result = self.qualify()
        self.assertEqual(result.returncode, 17, result.stderr + result.stdout)
        summary = json.loads((self.root / "target/conformance-out/summary.json").read_text())
        self.assertFalse(summary["overall_passed"])
        self.assertEqual([run["status"] for run in summary["runs"].values()], ["not_run"] * 3)

    def test_unusable_or_failed_cargo_build_never_launches_runner(self):
        (self.root / "bin").mkdir()
        self.env["PATH"] = str(self.root / "bin") + os.pathsep + self.env["PATH"]
        artifact = {"reason": "compiler-artifact", "manifest_path": str(self.root / "Cargo.toml"),
                    "target": {"kind": ["bin"], "name": "conformance"},
                    "executable": str(self.root / "target/release/conformance")}
        for label, messages, status in (
            ("other package", [dict(artifact, manifest_path=str(self.root / "other/Cargo.toml"))], 0),
            ("missing file", [dict(artifact, executable=str(self.root / "absent"))], 0),
            ("ambiguous", [artifact, dict(artifact, executable=str(self.root / "another"))], 0),
            ("failed build with artifact", [artifact], 73),
        ):
            with self.subTest(label=label):
                output = "\n".join(map(json.dumps, messages))
                self.executable("bin/cargo", f"#!/bin/sh\nprintf '%s\\n' {shlex.quote(output)}\nexit {status}\n")
                result = self.qualify()
                self.assertNotEqual(result.returncode, 0)
                self.assertFalse((self.root / "fixture-runs").exists())


if __name__ == "__main__":
    unittest.main()
