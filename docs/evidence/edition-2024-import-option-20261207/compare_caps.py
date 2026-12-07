"""Count pinned v35.1 native runner cases at Edition 2023 and 2024 caps."""

import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile


SUMMARY = re.compile(
    r"^CONFORMANCE SUITE (PASSED|FAILED): (\d+) successes, (\d+) skipped, "
    r"(\d+) expected failures, (\d+) unexpected failures"
)
CASE = re.compile(r"^conformance test: name=(.*?), request=(.*), response=(.*)$")
TYPE = re.compile(r'\bmessage_type: "([^"]+)"')
RESULT = re.compile(
    r"\b(protobuf_payload|json_payload|text_payload|skipped|parse_error|"
    r"serialize_error|runtime_error|timeout_error):"
)


def measure(runner, testee, edition, enforce_recommended):
    with tempfile.TemporaryDirectory() as reports:
        args = [runner, "--maximum_edition", edition, "--output_dir", reports, "--verbose"]
        if enforce_recommended:
            args.append("--enforce_recommended")
        args.append(testee)
        cases, summaries = {}, []
        with subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as proc:
            for line in proc.stdout:
                if summary := SUMMARY.match(line):
                    summaries.append(summary.groups())
                if case := CASE.match(line):
                    name, request, response = case.groups()
                    schema = TYPE.search(request)
                    result = RESULT.search(response)
                    if name in cases or not schema or not result:
                        raise ValueError(f"Unexpected verbose case: {name}")
                    cases[name] = (schema[1], result[1])
            if proc.wait():
                raise RuntimeError(f"Runner failed at edition {edition}: {summaries}")
    if summaries != [("PASSED", "5631", "0", "0", "0"), ("PASSED", "909", "0", "0", "0")]:
        raise ValueError(f"Unexpected v35.1 suite counts: {summaries}")
    if len(cases) != 6540:
        raise ValueError(f"Expected 6540 complete named cases; found {len(cases)}")
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runner", type=Path)
    parser.add_argument("testee", type=Path)
    args = parser.parse_args()
    first = None
    for edition in ("2023", "2024"):
        for recommended in (False, True):
            cases = measure(args.runner.resolve(), args.testee.resolve(), edition, recommended)
            if first is None:
                first = cases
            if first != cases:
                raise ValueError(f"Case differences at edition {edition}, recommended={recommended}")
            data = "".join("\t".join((name, *cases[name])) + "\n" for name in sorted(cases))
            digest = hashlib.sha256(data.encode()).hexdigest()
            print(edition, "recommended" if recommended else "default", len(cases), digest)
    counts = Counter(schema for schema, _ in first.values())
    print(json.dumps(dict(sorted(counts.items())), indent=2))


if __name__ == "__main__":
    main()
