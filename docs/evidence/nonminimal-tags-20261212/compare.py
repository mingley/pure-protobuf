"""Check generated and dynamic parsers using the same small wire fixtures."""
import csv
import difflib
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
ORIGINAL = REPO / "tests/proof/codec_benchmark/tests/repeated_wire.tsv"
# Field 76 shares its first tag byte with the unknown field 92.
MORE = {
    "known_three_byte_tag": "88 80 00 07",
    "known_four_byte_tag": "88 80 80 00 07",
    "known_five_byte_tag": "88 80 80 80 00 07",
    "known_six_byte_tag": "88 80 80 80 80 00 07",
    "illegal_zero_field": "00 07",
    "wide": "e0 04 07",
    "wide_packed": "e2 04 01 07",
    "wide_overlong_value": "e0 04 87 00",
    "wide_overlong_tag": "e0 84 00 07",
    "wide_overlong_packed_tag": "e2 84 00 01 07",
    "wide_truncated_tag": "e0 84",
    "unknown": "e0 05 07",
    "unknown_overlong_value": "e0 05 87 00",
    "unknown_overlong_tag": "e0 85 00 07",
    "unknown_bytes": "e2 05 01 07",
    "unknown_overlong_bytes_tag": "e2 85 00 01 07",
    "unknown_truncated_value": "e0 05 87",
    "extension": "a8 06 07",
    "extension_overlong_value": "a8 06 87 00",
    "extension_overlong_tag": "a8 86 00 07",
    "extension_overlong_both": "a8 86 00 87 00",
    "extension_truncated_tag": "a8 86",
    "extension_truncated_value": "a8 06 87",
}


def capture(directory):
    with ORIGINAL.open() as source:
        rows = list(csv.DictReader(source, delimiter="\t"))
    cases = {r["case"]: r["hex"] for r in rows}
    if len(rows) != 10 or len(cases) != 10 or cases.keys() & MORE.keys():
        raise ValueError("check repeated_wire.tsv against the ten original cases")
    cases.update(MORE)
    rust = subprocess.check_output(
        ["cargo", "run", "--locked", "--quiet"], cwd=HERE,
        input="\n".join(cases.values()) + "\n", text=True,
    ).splitlines()
    table = ["case\thex\tplain\ttyped\tdynamic\tpooled\tprost\tcpp\tupb"]
    for (name, wire), result in zip(cases.items(), rust, strict=True):
        values = result.split()
        if len(values) != 5:
            raise ValueError((name, values))
        for peer in ("cpp", "upb"):
            out = subprocess.check_output([directory / peer], input=bytes.fromhex(wire))
            values.append(out.decode("ascii").strip())
        table.append("\t".join([name, wire, *values]))
    return "\n".join(table) + "\n"


if __name__ == "__main__":
    observed = capture(Path(sys.argv[1]).resolve())
    expected = (HERE / "results.tsv").read_text()
    if observed != expected:
        sys.stderr.writelines(difflib.unified_diff(
            expected.splitlines(True), observed.splitlines(True), "recorded", "observed"
        ))
        raise SystemExit(1)
    print(f"Verified {len(observed.splitlines()) - 1} inputs on seven parser paths")
