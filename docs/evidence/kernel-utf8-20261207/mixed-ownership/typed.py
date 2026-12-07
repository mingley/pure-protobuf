#!/usr/bin/env python3
"""Replay generated Edition 2023 policy getters against pbrs, Google Rust and direct C/upb."""
import argparse
import csv
import importlib.util
import json
import os
from pathlib import Path
import shutil
import sys

HERE = Path(__file__).resolve().parent


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--evidence", type=Path, required=True,
                        help="project docs/evidence/kernel-utf8-20261207 directory")
    parser.add_argument("--stock", type=Path, required=True, help="e756bdd pbrs checkout")
    parser.add_argument("--prototype", type=Path, help="optional second checkout with versioned-design.patch")
    parser.add_argument("--output", type=Path, required=True, help="fresh directory")
    args = parser.parse_args()
    ev = args.evidence.resolve()
    replay = module("replay", ev / "replay.py")
    check = module("policy_check", ev / "policy/check.py")
    if replay.run(["protoc", "--version"]).strip() != "libprotoc 35.1":
        sys.exit("requires protoc 35.1")
    out = args.output.resolve()
    out.mkdir()
    os.environ.setdefault("CARGO_TARGET_DIR", str(out / "target"))
    gen = out / "src"
    gen.mkdir()
    replay.run(["protoc", f"-I{ev}", f"--rust_out={gen}",
                "--rust_opt=experimental-codegen=enabled,kernel=upb", ev / "fixture.proto"])
    shutil.copyfile(ev / "driver.rs", gen / "main.rs")
    data = []
    modules = []
    calls = []
    for default in ("VERIFY", "NONE"):
        name = default.lower()
        sub = gen / name
        sub.mkdir()
        cases = check.generate(sub, default)
        modules.append(f'#[path="{name}/generated.rs"] mod {name};')
        for n, row in enumerate(cases):
            data.append(row)
            calls.append(f"    probe!({name}::C{n});")
    driver = "\n".join(modules) + r"""
use protobuf::{Parse, Serialize};
macro_rules! probe {
    ($ty:ty) => {{
        for field in [1u8, 2u8] {
            let wire = [field * 8 + 2, 1, 255];
            let msg = <$ty>::parse(&wire);
            let partial = <$ty>::parse_dont_enforce_required(&wire);
            assert_eq!(msg.is_ok(), partial.is_ok());
            if let Ok(m) = msg {
                let text: &protobuf::ProtoStr = if field == 1 { m.a() } else { m.b().get(0).unwrap() };
                assert_eq!(text.as_bytes(), &[255]);
                assert!(text.to_str().is_err());
                assert_eq!(m.serialize().unwrap(), wire);
                println!("NONE");
            } else {
                println!("VERIFY");
            }
        }
    }};
}
fn main() {
""" + "\n".join(calls) + "\n}\n"
    (gen / "policy.rs").write_text(driver)
    fixture = list(csv.DictReader((ev / "results.csv").open()))
    inputs = "".join(f"{r['message']} {r['wire_hex']}\n" for r in fixture)
    results = {}
    modes = [("google", None), ("stock", args.stock)]
    if args.prototype:
        modes.append(("prototype", args.prototype))
    for arm, source in modes:
        pkg = out / arm
        pkg.mkdir()
        shutil.copytree(gen, pkg / "src")
        dep = '"=4.35.1-release"' if source is None else '{package="pbrs",path=' + json.dumps(str(source.resolve())) + '}'
        main_name = f"typed-utf8-{arm}"
        policy_name = main_name + "-policy"
        (pkg / "Cargo.toml").write_text(
            f'[package]\nname="{main_name}"\nversion="0.0.0"\nedition="2021"\n[workspace]\n'
            f'[[bin]]\nname="{policy_name}"\npath="src/policy.rs"\n[dependencies]\nprotobuf={dep}\n')
        exe, messages = replay.build(pkg, main_name)
        column = "pbrs_after" if arm == "stock" else "google_rust_upb"
        replay.parse_rows(exe, inputs, fixture, column)
        if arm == "google":
            include, archive = replay.google_upb(pkg, messages)
        if arm == "stock":
            (pkg / "src/bin").mkdir()
            shutil.copyfile(HERE / "ownership.rs", pkg / "src/bin/ownership.rs")
            witness, _ = replay.build(pkg, "ownership")
            print(replay.run([witness]).strip(), file=sys.stderr)
        exe, _ = replay.build(pkg, policy_name)
        results[arm] = replay.run([exe]).splitlines()
    direct = out / "c-fixture"
    replay.c_compiler(ev / "peer.c", direct, include, archive)
    replay.parse_rows(direct, inputs, fixture, "direct_c_upb")
    replay.c_compiler(ev / "policy/check.c", out / "c-policy", include, archive)
    raw = check.inspect(out / "c-policy", [case[-1] for case in data])
    results["direct_c"] = []
    for line in raw:
        tag, a, b = line.split()
        assert tag == "VALID"
        results["direct_c"].extend((a, b))
    assert len(data) == 36 and all(len(v) == 72 for v in results.values())
    with (out / "typed.csv").open("w", newline="") as out_file:
        writer = csv.writer(out_file, lineterminator="\n")
        writer.writerow(["file_default", "singular_setting", "repeated_setting", "extra_bytes",
                         "descriptor", "field", *results])
        for i, case in enumerate(data):
            default, a, b, _, _ = case
            pair = [default if x == "inherit" else x for x in (a, b)]
            for field in (1, 2):
                j = 2 * i + field - 1
                obs = {k: v[j] for k, v in results.items()}
                for k, val in obs.items():
                    expected = "NONE" if k == "stock" and pair[0] != pair[1] else pair[field - 1]
                    if val != expected:
                        raise ValueError(f"{case} field {field} {k}: got {val}, expected {expected}")
                writer.writerow([*case, field, *obs.values()])
    print(f"Verified 54 wire fixtures and 72 typed field decisions for {', '.join(results)}.")


if __name__ == "__main__":
    main()
