"""Generate and verify file defaults and every pair of two string-field overrides."""
import csv
from itertools import product
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory


def override(setting):
    return "" if setting == "inherit" else f" [features.utf8_validation = {setting}]"


def generate(root, default):
    declarations = ['edition = "2023";', f"option features.utf8_validation = {default};"]
    settings = ("inherit", "VERIFY", "NONE")
    cases = list(product(settings, settings, (False, True)))
    for index, (singular, repeated, has_bytes) in enumerate(cases):
        declarations.append(
            f"message C{index} {{ string a = 1{override(singular)};"
            f" repeated string b = 2{override(repeated)};"
            + (" bytes c = 3;" if has_bytes else "") + " }"
        )
    schema = root / "policy.proto"
    schema.write_text("\n".join(declarations) + "\n")
    subprocess.run(["protoc", f"-I{root}", f"--rust_out={root}",
                    "--rust_opt=experimental-codegen=enabled,kernel=upb", schema], check=True)
    generated = (root / "policy.u.pb.rs").read_text()
    descriptors = re.findall(r'build_mini_table\("([^"]*)"\)', generated)
    return [(default, *case, descriptor) for case, descriptor in zip(cases, descriptors, strict=True)]


def inspect(executable, descriptors):
    return subprocess.check_output([executable], input="\n".join(descriptors) + "\n", text=True).splitlines()


def main(c_peer, rust_table):
    with TemporaryDirectory() as directory:
        cases = [case for default in ("VERIFY", "NONE") for case in generate(Path(directory), default)]
    descriptors = [case[-1] for case in cases]
    official = inspect(c_peer, descriptors)
    candidate = inspect(rust_table, descriptors)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["file_default", "singular_setting", "repeated_setting", "extra_bytes_field",
                     "descriptor", "c_singular", "c_repeated", "candidate_table_policy"])
    for case, c_policy, rust_policy in zip(cases, official, candidate, strict=True):
        default, singular, repeated, has_bytes, descriptor = case
        expected = [default if setting == "inherit" else setting for setting in (singular, repeated)]
        if c_policy.split() != ["VALID", *expected]:
            sys.exit(f"{case}: expected Google decoder policies {expected}, got {c_policy}")
        table_policy = "VERIFY" if expected == ["VERIFY", "VERIFY"] else "NONE"
        if rust_policy != table_policy:
            sys.exit(f"{case}: expected table policy {table_policy}, got {rust_policy}")
        writer.writerow([default, singular, repeated, has_bytes, descriptor, *expected, rust_policy])
    error, = inspect(c_peer, ["$M1T"])
    if not error.startswith("INVALID ") or "Cannot flip ValidateUtf8 on field 1" not in error:
        sys.exit(f"Google C/upb accepted the invalid combination or returned an unexpected error: {error}")


if __name__ == "__main__":
    main(*sys.argv[1:])
