"""Release-script tests that cannot contact a registry or upload crates."""

import json
import os
import re
import shutil
import tarfile
import subprocess
import tempfile
import textwrap
import tomllib
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
# In publish order.
MANIFESTS = {
    "pbrs": "Cargo.toml",
    "protobuf-tonic-derive": "protobuf-tonic-derive/Cargo.toml",
    "protobuf-tonic": "protobuf-tonic/Cargo.toml",
    "pbrs-grpc": "pbrs-grpc/Cargo.toml",
    "protobuf-tonic-build": "protobuf-tonic-build/Cargo.toml",
}


class PublishScriptTest(unittest.TestCase):
    def run_script(
        self, *, dry_run: bool | str, curl_code: str,
        publish_exit: int = 3, git_dirty: bool = False,
        mismatched_dependency: tuple[str, str, str, str] | None = None,
        curl_codes: tuple[str, ...] = (), registry_token: str = "not-a-real-token",
        collect_artifacts: bool = False, stale_archives: bool = False,
        missing_archive: str | None = None,
    ):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            repo = root / "repo"
            for relative in ("scripts/publish-crates.sh", *MANIFESTS.values()):
                destination = repo / relative
                destination.parent.mkdir(parents=True, exist_ok=True)
                destination.write_bytes((ROOT / relative).read_bytes())
            if mismatched_dependency:
                crate, section, dependency, kind = mismatched_dependency
                manifest = repo / crate / "Cargo.toml"
                content = manifest.read_text()
                header = f"[{section}]\n"
                start = content.index(header) + len(header)
                end = content.find("\n[", start)
                if end < 0:
                    end = len(content)
                block = content[start:end]

                def mismatch(match):
                    line = match.group()
                    if kind == "version":
                        return re.sub(r'version = "[^"]+"', 'version = "9.9.9"', line)
                    if kind == "path":
                        return re.sub(r'path = "[^"]+"', 'path = "../not-ours"', line)
                    raise AssertionError(f"unknown mismatch kind: {kind}")

                mismatched, count = re.subn(
                    rf'(?m)^{dependency} = \{{ version = "[^"]+", path = "[^"]+" \}}$',
                    mismatch,
                    block,
                    count=1,
                )
                self.assertEqual(count, 1, f"missing {dependency} constraint in {crate} {section}")
                manifest.write_text(content[:start] + mismatched + content[end:])
            bin_dir = root / "bin"
            bin_dir.mkdir()
            calls_path = root / "calls.txt"
            curl = bin_dir / "curl"
            curl.write_text(textwrap.dedent(r"""
                #!/usr/bin/env python3
                import json
                import os
                from pathlib import Path
                import sys

                calls = Path(os.environ["FAKE_CALLS_FILE"])
                previous = calls.read_text().splitlines() if calls.exists() else []
                index = previous.count("curl")
                with calls.open("a") as output:
                    output.write("curl\n")
                codes = json.loads(os.environ["FAKE_CURL_CODES"])
                code = codes[index] if index < len(codes) else os.environ["FAKE_CURL_CODE"]
                if code == "network_error":
                    raise SystemExit(7)
                if code == "404_then_200":
                    code = "404" if index == 0 else "200"
                print(code, end="")
            """).lstrip())
            cargo = bin_dir / "cargo"
            cargo.write_text(textwrap.dedent(r"""
                #!/usr/bin/env python3
                import os
                from pathlib import Path
                import sys
                import tomllib

                args = sys.argv[1:]
                with Path(os.environ["FAKE_CALLS_FILE"]).open("a") as output:
                    output.write("cargo " + " ".join(args) + "\n")
                if args[0] == "publish" and int(os.environ["FAKE_PUBLISH_EXIT"]):
                    raise SystemExit(int(os.environ["FAKE_PUBLISH_EXIT"]))
                if args[0] in ("package", "publish"):
                    name = args[args.index("-p") + 1]
                    root = Path(os.environ["FAKE_REPO_ROOT"])
                    manifest = root / ("" if name == "pbrs" else name) / "Cargo.toml"
                    package = tomllib.loads(manifest.read_text())["package"]
                    target = Path(os.environ.get("CARGO_TARGET_DIR", str(root / "target")))
                    if not target.is_absolute():
                        target = root / target
                    package_dir = target / "package"
                    package_dir.mkdir(parents=True, exist_ok=True)
                    archive = package_dir / f"{name}-{package['version']}.crate"
                    archive.write_text(f"mock archive from {args[0]}\n")
            """).lstrip())
            git = bin_dir / "git"
            git.write_text(
                "#!/usr/bin/env bash\n"
                "printf 'git %s\\n' \"$*\" >> \"$FAKE_CALLS_FILE\"\n"
                "if [[ \"$1\" == diff && \"$FAKE_GIT_DIRTY\" == 1 ]]; then exit 1; fi\n"
            )
            curl.chmod(0o755)
            cargo.chmod(0o755)
            git.chmod(0o755)
            env = os.environ.copy()
            env.update(
                {
                    "PATH": f"{bin_dir}{os.pathsep}{env['PATH']}",
                    "DRY_RUN": ("1" if dry_run else "0") if isinstance(dry_run, bool) else dry_run,
                    "FAKE_CALLS_FILE": str(calls_path),
                    "FAKE_CURL_CODE": curl_code,
                    "FAKE_CURL_CODES": json.dumps(curl_codes),
                    "FAKE_REPO_ROOT": str(repo),
                    "FAKE_PUBLISH_EXIT": str(publish_exit),
                    "FAKE_GIT_DIRTY": "1" if git_dirty else "0",
                    "CARGO_REGISTRY_TOKEN": registry_token,
                }
            )
            # Keep the fixture independent of the caller's build target.
            env.pop("CARGO_TARGET_DIR", None)
            package_dir = repo / "target/package"
            if stale_archives:
                package_dir.mkdir(parents=True)
                (package_dir / "unrelated-9.9.9.crate").write_text("stale unrelated archive\n")
                (package_dir / "pbrs-0.0.0.crate").write_text("stale old version\n")
            proc = subprocess.run(
                ["bash", str(repo / "scripts/publish-crates.sh")], cwd=repo, env=env,
                capture_output=True, text=True, timeout=20,
            )
            collection = None
            if proc.returncode == 0 and collect_artifacts:
                if missing_archive:
                    for relative in MANIFESTS.values():
                        package = tomllib.loads((repo / relative).read_text())["package"]
                        if package["name"] == missing_archive:
                            (package_dir / f"{package['name']}-{package['version']}.crate").unlink()
                workflow = (ROOT / ".github/workflows/release.yml").read_text()
                step = workflow.split("      - name: Collect packaged crates\n", 1)[1]
                step = step.split("\n      - name:", 1)[0]
                script = textwrap.dedent(step.split("        run: |\n", 1)[1])
                collection = subprocess.run(
                    ["bash", "-c", script], cwd=repo, env=env,
                    capture_output=True, text=True, timeout=20,
                )
            calls = calls_path.read_text().splitlines() if calls_path.exists() else []
            artifacts = {
                "collection": collection,
                "packaged": sorted(archive.name for archive in package_dir.glob("*.crate")),
                "collected": {
                    archive.name: archive.read_text()
                    for archive in (repo / "dist").glob("*.crate")
                },
            }
            return proc, calls, artifacts

    def test_registry_failure_does_not_try_to_publish(self):
        for code in ("401", "429", "503", "network_error"):
            with self.subTest(code=code):
                proc, calls, _ = self.run_script(dry_run=False, curl_code=code)
                self.assertNotEqual(proc.returncode, 0)
                self.assertNotIn("cargo publish", "\n".join(calls))
                self.assertIn("crates.io API", proc.stderr)

    def test_dry_run_packs_without_registry_access(self):
        proc, calls, _ = self.run_script(dry_run=True, curl_code="network_error")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertFalse(any(call == "curl" for call in calls))
        packages = [call for call in calls if call.startswith("cargo package")]
        self.assertEqual([call.split()[3] for call in packages], list(MANIFESTS))
        patched = [
            re.findall(r'--config patch\.crates-io\.([\w-]+)\.path=".*?/pbrs-release-stage\.[^/"]+(/[^"]*)?"', call)
            for call in packages
        ]
        core = ("pbrs", "")
        self.assertEqual(patched, [
            [], [], [core, ("protobuf-tonic-derive", "/protobuf-tonic-derive")], [core], [],
        ])
        self.assertTrue(any(call.startswith("git worktree add ") for call in calls))
        self.assertTrue(any(call.startswith("git worktree remove ") for call in calls))

    def test_dry_run_refuses_dirty_shipping_sources(self):
        proc, calls, _ = self.run_script(
            dry_run=True, curl_code="network_error", git_dirty=True,
        )
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("requires committed crate sources", proc.stderr)
        self.assertFalse(any(call.startswith("cargo package") for call in calls))

    def expected_archives(self):
        archives = set()
        for relative in MANIFESTS.values():
            package = tomllib.loads((ROOT / relative).read_text())["package"]
            archives.add(f"{package['name']}-{package['version']}.crate")
        return archives

    def assert_complete_collection(self, artifacts):
        collection = artifacts["collection"]
        self.assertIsNotNone(collection)
        self.assertEqual(collection.returncode, 0, collection.stderr + collection.stdout)
        self.assertEqual(set(artifacts["collected"]), self.expected_archives())

    def test_all_existing_versions_repack_and_collect_without_upload_or_token(self):
        proc, calls, artifacts = self.run_script(
            dry_run=False, curl_code="200", registry_token="", collect_artifacts=True,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertFalse(any(call.startswith("cargo publish") for call in calls))
        self.assertEqual(sum(call.startswith("cargo package") for call in calls), 5)
        self.assertEqual(sum(call == "curl" for call in calls), 5)
        self.assert_complete_collection(artifacts)
        self.assertTrue(all(value == "mock archive from package\n" for value in artifacts["collected"].values()))

    def test_partial_retry_collects_existing_and_newly_published_versions(self):
        proc, calls, artifacts = self.run_script(
            dry_run=False, curl_code="network_error", publish_exit=0,
            curl_codes=("200", "200", "404", "200", "200", "200"), collect_artifacts=True,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        operations = [call for call in calls if call.startswith("cargo ")]
        self.assertEqual(operations, [
            "cargo package -p pbrs --no-verify",
            "cargo package -p protobuf-tonic-derive --no-verify",
            "cargo publish -p protobuf-tonic",
            "cargo package -p pbrs-grpc --no-verify",
            "cargo package -p protobuf-tonic-build --no-verify",
        ])
        self.assertEqual(sum(call == "curl" for call in calls), 6)
        self.assert_complete_collection(artifacts)
        self.assertEqual(sum(value == "mock archive from publish\n" for value in artifacts["collected"].values()), 1)

    def test_collection_ignores_unrelated_and_old_version_archives(self):
        proc, _, artifacts = self.run_script(
            dry_run=False, curl_code="200", registry_token="",
            collect_artifacts=True, stale_archives=True,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("unrelated-9.9.9.crate", artifacts["packaged"])
        self.assertIn("pbrs-0.0.0.crate", artifacts["packaged"])
        self.assert_complete_collection(artifacts)

    def test_collection_rejects_a_missing_expected_archive(self):
        proc, _, artifacts = self.run_script(
            dry_run=False, curl_code="200", registry_token="",
            collect_artifacts=True, missing_archive="protobuf-tonic",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertNotEqual(artifacts["collection"].returncode, 0)
        self.assertIn("missing release archive:", artifacts["collection"].stderr)
        self.assertEqual(artifacts["collected"], {})

    def test_new_version_waits_for_index_before_continuing(self):
        proc, calls, _ = self.run_script(dry_run=False, curl_code="404_then_200", publish_exit=0)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(sum(call.startswith("cargo publish") for call in calls), 1)
        self.assertEqual(sum(call == "curl" for call in calls), 6)

    def test_mismatched_internal_dependency_fails_before_registry_or_packaging(self):
        edges = [
            (crate, section, "pbrs")
            for crate in ("protobuf-tonic", "pbrs-grpc")
            for section in ("build-dependencies", "dependencies")
        ]
        edges.append(("protobuf-tonic", "dependencies", "protobuf-tonic-derive"))
        for crate, section, dependency in edges:
            for kind in ("version", "path"):
                for dry_run in (False, True):
                    with self.subTest(
                        crate=crate, section=section, dependency=dependency,
                        kind=kind, dry_run=dry_run,
                    ):
                        proc, calls, _ = self.run_script(
                            dry_run=dry_run,
                            curl_code="404",
                            mismatched_dependency=(crate, section, dependency, kind),
                        )
                        self.assertNotEqual(proc.returncode, 0)
                        reason = "must require" if kind == "version" else "must point"
                        self.assertIn(f"{crate} {section}.{dependency} {reason}", proc.stderr)
                        self.assertFalse(any(call == "curl" for call in calls))
                        self.assertFalse(any(call.startswith("cargo ") for call in calls))

    def test_invalid_dry_run_mode_does_not_turn_into_upload(self):
        proc, calls, _ = self.run_script(dry_run="yes", curl_code="404")
        self.assertNotEqual(proc.returncode, 0)
        self.assertFalse(any(call.startswith("cargo publish") for call in calls))
        self.assertIn("DRY_RUN", proc.stderr)


@unittest.skipUnless(shutil.which("git") and shutil.which("cargo"), "requires Git and Cargo")
class RealPublishDryRunTest(unittest.TestCase):
    names = tuple(MANIFESTS)
    internal = {
        "protobuf-tonic": ("pbrs", "protobuf-tonic-derive"),
        "pbrs-grpc": ("pbrs",),
    }
    future_asset = "docs/evidence/future packaged asset.txt"
    adapter_readme = "docs/evidence/remapped adapter readme.md"
    corpus_file = "docs/evidence/unrelated.csv"

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.repo = self.root / "repository"
        self.caller = self.root / "linked caller"
        self.stages = self.root / "stage directories"
        self.log = self.root / "package calls.jsonl"
        self.output = self.root / "release target"
        self.git = shutil.which("git")
        self.cargo = shutil.which("cargo")  # Preserve rustup's argv[0].
        self.repo.mkdir()
        self.stages.mkdir()
        self.env = {
            **os.environ,
            "CARGO_HOME": str(self.root / "cargo-home"),
            "CARGO_NET_OFFLINE": "true",
            "CARGO_TARGET_DIR": str(self.output),
            "GIT_ALLOW_PROTOCOL": "file",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": os.devnull,
            "TMPDIR": str(self.stages),
        }
        for key in ("GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE",
                    "GIT_PREFIX", "RELEASE_TAG", "CARGO_REGISTRY_TOKEN"):
            self.env.pop(key, None)
        self.run_in(self.repo, self.git, "init", "-q")
        self.write("scripts/publish-crates.sh", (ROOT / "scripts/publish-crates.sh").read_text())
        self.write("Cargo.toml", textwrap.dedent("""\
            [workspace]
            members = [".", "protobuf-tonic", "protobuf-tonic-derive", "protobuf-tonic-build", "pbrs-grpc", "examples/another-member"]
            resolver = "2"
            [package]
            name = "pbrs"
            version = "0.1.0"
            edition = "2021"
            include = ["/src/**", "/clippy.toml"]
        """))
        self.write("clippy.toml", "# shipped configuration\n")
        self.write("src/lib.rs", "pub fn greeting() {}\n")
        for name in self.names[1:]:
            self.write(f"{name}/Cargo.toml", textwrap.dedent(f"""\
                [package]
                name = "{name}"
                version = "0.1.0"
                edition = "2021"
            """) + "".join(
                f"[{section}]\n" + "".join(
                    f'{dependency} = {{ version = "0.1.0", path = "{self.source(dependency)}" }}\n'
                    for dependency in self.internal[name]
                )
                for section in ("dependencies", "build-dependencies") if name in self.internal
            ))
            self.write(f"{name}/src/lib.rs", "pub fn greeting() {}\n")
        self.write("examples/another-member/Cargo.toml",
                   '[package]\nname = "extra-member"\nversion = "0.1.0"\nedition = "2021"\n')
        self.write("examples/another-member/src/main.rs", "fn main() {}\n")
        self.write(self.corpus_file, "one,two\n")
        self.write(self.future_asset, "published corpus fixture\n")
        self.write(self.adapter_readme, "# Adapter from the corpus\n")
        self.run_in(self.repo, self.cargo, "generate-lockfile", "--offline")
        self.bin_dir = self.root / "bin"
        self.bin_dir.mkdir()
        proxy = self.bin_dir / "cargo"
        proxy.write_text(textwrap.dedent("""\
            #!/usr/bin/env python3
            import json, os, sys
            from pathlib import Path
            args = sys.argv[1:]
            if args[0] != "package" or "--offline" not in args:
                raise SystemExit("this fixture permits only offline Cargo packaging")
            if "--list" not in args and "-l" not in args:
                assert "--no-verify" in args
                name = args[args.index("-p") + 1]
                with Path(os.environ["PACKAGE_EVENTS"]).open("a") as log:
                    print(json.dumps({"name": name, "cwd": str(Path.cwd()),
                                      "corpus_on_disk": Path(os.environ["CORPUS_FILE"]).exists()}),
                          file=log)
                if os.environ.get("FAIL_PACKAGE") == name:
                    sys.exit(57)
            os.execv(os.environ["FIXTURE_CARGO"], [os.environ["FIXTURE_CARGO"], *args])
        """))
        proxy.chmod(0o755)
        curl = self.bin_dir / "curl"
        curl.write_text("#!/bin/sh\nexit 93\n")
        curl.chmod(0o755)

    @staticmethod
    def source(name):
        return ".." if name == "pbrs" else f"../{name}"

    def write(self, name, text):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def run_in(self, cwd, *args, env=None, check=True):
        proc = subprocess.run(args, cwd=cwd, env=self.env if env is None else env,
                              capture_output=True, text=True, timeout=30)
        if check:
            self.assertEqual(proc.returncode, 0, f"{args}\n{proc.stdout}{proc.stderr}")
        return proc

    def start_caller(self, *, asset=False, readme=False):
        if asset:
            manifest = self.repo / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace('"/clippy.toml"]',
                                '"/clippy.toml", "/docs/evidence/future *.txt"]'))
        if readme:
            manifest = self.repo / "protobuf-tonic/Cargo.toml"
            manifest.write_text(manifest.read_text().replace("[dependencies]",
                                f'readme = "../{self.adapter_readme}"\n[dependencies]'))
        self.run_in(self.repo, self.git, "add", ".")
        self.run_in(self.repo, self.git, "-c", "user.name=Fixture", "-c",
                    "user.email=fixture@example.invalid", "commit", "-qm", "release fixture")
        self.sha = self.run_in(self.repo, self.git, "rev-parse", "HEAD").stdout.strip()
        self.run_in(self.repo, self.git, "worktree", "add", "--quiet", "--detach", self.caller, "HEAD")
        (self.caller / "local-notes").write_text("keep these working notes\n")

    def rehearse(self, **extra_env):
        env = {**self.env, "DRY_RUN": "1", "FIXTURE_CARGO": self.cargo,
               "PACKAGE_EVENTS": str(self.log), "CORPUS_FILE": self.corpus_file,
               "PATH": str(self.bin_dir) + os.pathsep + self.env["PATH"], **extra_env}
        # A call from a Git hook must not redirect stage updates to this index.
        poison_index = self.root / "index override"
        env["GIT_INDEX_FILE"] = str(poison_index)
        snapshot = self.state()
        proc = self.run_in(self.caller, "bash", "scripts/publish-crates.sh", env=env, check=False)
        self.assertEqual(self.state(), snapshot)
        self.assertFalse(poison_index.exists())
        self.assertEqual(list(self.stages.iterdir()), [])
        return proc

    def state(self):
        git_dir = Path(self.run_in(self.caller, self.git, "rev-parse", "--absolute-git-dir").stdout.strip())
        worktree_settings = [git_dir / "config.worktree", git_dir / "info/sparse-checkout"]
        return (
            (self.repo / ".git/config").read_bytes(),
            [path.read_bytes() if path.exists() else None for path in worktree_settings],
            (self.caller / "Cargo.lock").read_bytes(),
            (self.caller / "local-notes").read_bytes(),
            self.run_in(self.caller, self.git, "ls-files", "-v", "--stage").stdout,
            self.run_in(self.caller, self.git, "status", "--porcelain").stdout,
            self.run_in(self.repo, self.git, "worktree", "list", "--porcelain").stdout,
        )

    def compare_full_archives(self):
        full = self.root / "full control"
        reference = self.root / "control target"
        self.run_in(self.repo, self.git, "worktree", "add", "--quiet", "--detach", full, self.sha)
        for name in self.names:
            args = ["package", "-p", name, "--no-verify", "--offline", "--allow-dirty"]
            for dependency in self.internal.get(name, ()):
                path = full if dependency == "pbrs" else full / dependency
                args.extend(["--config", f'patch.crates-io.{dependency}.path="{path}"'])
            self.run_in(full, self.cargo, *args, env={**self.env, "CARGO_TARGET_DIR": str(reference)})
            filename = f"{name}-0.1.0.crate"
            archive = self.output / "package" / filename
            self.assertEqual(archive.read_bytes(), (reference / "package" / filename).read_bytes())
            with tarfile.open(archive) as tar:
                vcs = json.load(tar.extractfile(f"{name}-0.1.0/.cargo_vcs_info.json"))
            self.assertEqual(vcs["git"]["sha1"], self.sha)
            self.assertFalse(vcs["git"].get("dirty", False))
            self.assertEqual(vcs["path_in_vcs"], "" if name == "pbrs" else name)

    def test_nested_worktree_omits_corpus_and_matches_full_packages(self):
        self.start_caller()
        corpus = self.caller / self.corpus_file
        corpus.write_text("in-progress research\n")
        proc = self.rehearse()
        self.assertEqual(corpus.read_text(), "in-progress research\n")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        events = [json.loads(row) for row in self.log.read_text().splitlines()]
        self.assertEqual([row["name"] for row in events], list(self.names))
        for row in events:
            self.assertEqual(Path(row["cwd"]).parent, self.stages)
            self.assertFalse(row["corpus_on_disk"], row)
        self.compare_full_archives()

    def check_restored_member(self, name, member, expected):
        proc = self.rehearse()
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.compare_full_archives()
        with tarfile.open(self.output / "package" / f"{name}-0.1.0.crate") as tar:
            self.assertEqual(tar.extractfile(f"{name}-0.1.0/{member}").read(), expected)

    def test_future_root_include_restores_the_packaged_file(self):
        self.start_caller(asset=True)
        self.check_restored_member("pbrs", self.future_asset, b"published corpus fixture\n")

    def test_adapter_readme_restores_the_remapped_corpus_file(self):
        self.start_caller(readme=True)
        self.check_restored_member("protobuf-tonic", Path(self.adapter_readme).name,
                                   b"# Adapter from the corpus\n")

    def test_sparse_caller_keeps_its_own_index_and_uses_committed_inputs(self):
        self.start_caller(asset=True)
        self.run_in(self.caller, self.git, "sparse-checkout", "set", "--no-cone",
                    "/*", f"!/{self.future_asset}")
        self.assertFalse((self.caller / self.future_asset).exists())
        self.check_restored_member("pbrs", self.future_asset, b"published corpus fixture\n")
        self.assertFalse((self.caller / self.future_asset).exists())

    def test_failed_package_removes_staging_worktree(self):
        self.start_caller()
        proc = self.rehearse(FAIL_PACKAGE="protobuf-tonic")
        self.assertNotEqual(proc.returncode, 0)
        events = [json.loads(row) for row in self.log.read_text().splitlines()]
        self.assertEqual([row["name"] for row in events],
                         ["pbrs", "protobuf-tonic-derive", "protobuf-tonic"])

    def test_changed_future_packaged_source_refuses_stale_head(self):
        self.start_caller(asset=True)
        asset = self.caller / self.future_asset
        asset.write_text("uncommitted release content\n")
        proc = self.rehearse()
        self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertFalse(self.log.exists())
        self.assertEqual(asset.read_text(), "uncommitted release content\n")

    def test_manifest_included_gitignored_file_cannot_disappear_from_release(self):
        self.start_caller(asset=True)
        filename = "docs/evidence/future ignored.txt"
        with (self.repo / ".git/info/exclude").open("a") as excludes:
            excludes.write(f"\n/{filename}\n")
        ignored = self.caller / filename
        ignored.write_text("not committed\n")
        self.assertEqual(self.run_in(self.caller, self.git, "ls-files", "--others",
                                    "--exclude-standard", "--", filename).stdout, "")
        proc = self.rehearse()
        self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertFalse(self.log.exists())
        self.assertEqual(ignored.read_text(), "not committed\n")


if __name__ == "__main__":
    unittest.main()
