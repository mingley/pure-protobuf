"""Run the six named cases against pbrs using the repository's pinned runner."""
import ast
import json
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
BUILD = ROOT / "target/conformance-build"
stamp = " ".join((ROOT / "vendor/google" / f).read_text().strip() for f in ("PIN", "SHA"))
assert (BUILD / ".pbrs-protobuf-pin").read_text().strip() == stamp
cases = {}
args = [BUILD / "conformance_test_runner", "--maximum_edition", "2023",
        "--enforce_recommended", "--verbose"]
for row in (HERE / "cases.txt").read_text().splitlines():
    if not row[0].isupper():
        continue
    name, schema, mode, wire, _, payload = row.split(" ", 5)
    assert schema == "legacy"
    prefix = "Recommended" if wire == "err" else "Required"
    suffix = "" if wire == "err" else ".ProtobufOutput"
    test = f"{prefix}.Proto3.JsonInput.{name}{suffix}"
    cases[test] = (mode, wire, payload)
    args.extend(["--test", test])
assert len(cases) == 6
with TemporaryDirectory() as temp:
    log = subprocess.check_output([*args, "--output_dir", temp, ROOT / "target/release/conformance"],
                                  stderr=subprocess.STDOUT, text=True)
assert "SUITE PASSED: 6 successes, 0 skipped, 0 expected failures, 0 unexpected failures" in log
print(stamp)
for line in log.splitlines():
    if not line.startswith("conformance test: name="):
        continue
    test = line.partition("name=")[2].partition(",")[0]
    mode, wire, payload = cases.pop(test)
    assert 'message_type: "protobuf_test_messages.proto3.TestAllTypesProto3"' in line
    assert ("JSON_IGNORE_UNKNOWN_PARSING_TEST" in line) == (mode == "ignore")
    raw = line.partition("json_payload: ")[2].partition(" requested_output_format:")[0]
    # Preserve duplicate names and their order while ignoring insignificant whitespace.
    actual = json.loads(json.loads(raw), object_pairs_hook=list)
    assert actual == json.loads(payload, object_pairs_hook=list)
    if wire == "err":
        assert 'parse_error: "parse error"' in line
    else:
        encoded = line.partition("protobuf_payload: ")[2].strip()
        assert re.fullmatch(r'"(?:\\[0-7]{3})*"', encoded)
        assert (ast.literal_eval("b" + encoded).hex() or "empty") == wire
    print(test, wire)
assert not cases
