"""Run from the repository root with python3 -B docs/benchmarks/test_targets.py."""
from collections import defaultdict
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from runpy import run_path
import csv
import gzip
import json
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import targets


def report(*flags):
    text = subprocess.check_output([sys.executable, "-B", targets.__file__, *flags], text=True)
    rows = [line.strip("| ").split(" | ") for line in text.splitlines() if line.startswith("| ")]
    return rows[2:]


class Targets(unittest.TestCase):
    def test_direction_and_rejected_values(self):
        for metric in ("CPU", "p50", "p99", "Time"):
            self.assertEqual(targets.ratios(metric, [(1, 2), (3, 1)]), [2, 1 / 3])
        self.assertEqual(targets.ratios("throughput", [(1, 2), (3, 1)]), [0.5, 3])
        for bad in ([], [(True, 1)], [(0, 1)], [(1, -2)], [(float("nan"), 1)], [(1, float("inf"))]):
            with self.assertRaises(ValueError):
                targets.ratios("CPU", bad)

    def test_thresholds_precede_rounding_and_keep_p99_separate(self):
        # 1.4999 rounds to 1.500 for display. Exact 3/2 qualifies in either direction.
        near = targets.ratios("throughput", [(1.4999, 1), (2, 1), (3, 1)])
        exact = targets.ratios("throughput", [(3, 2)] * 3)
        tails = targets.ratios("p99", [(2, 3), (2, 3), (2, 3)])
        data = {("peer", "throughput"): {"near": near, "exact": exact},
                ("peer", "p99"): {"near": tails, "exact": tails}}
        output = StringIO()
        with redirect_stdout(output):
            targets.overview(data)
        self.assertIn("| peer | throughput | 1/2 | 5/6 | 2/2 | 0/2 | 0/2 |", output.getvalue())
        data["peer", "p99"]["exact"] = targets.ratios("p99", [(2.0001, 3), (2, 3), (2, 3)])
        output = StringIO()
        with redirect_stdout(output):
            targets.overview(data)
        self.assertIn("| peer | throughput | 1/2 | 5/6 | 1/2 | 0/2 | 0/2 |", output.getvalue())

    def test_setters_only_compare_matching_work_in_the_new_build(self):
        header = "mode,block,case,variant,peer,iters,cpu_ns\n"
        pbrs = "cpu,0,set,new,pbrs,16,19\n"
        prost = "cpu,0,set,new,prost,16,11\n"

        def read(rows):
            return list(targets.setter_pairs(StringIO(header + rows), {"set": 16}, 1, "test"))

        rows = pbrs + prost + pbrs.replace("new", "base") + prost.replace("cpu", "alloc")
        self.assertEqual(read(rows)[0][-1], [(19, 11)])
        for invalid in (pbrs, rows + pbrs, rows.replace("16,11", "32,11"),
                        rows.replace("0,set,new,prost", "1,set,new,prost")):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                read(invalid)

    def test_strings_require_complete_runs_and_same_build_peer(self):
        folder = targets.EVIDENCE / "owned-string-inputs"
        report = subprocess.check_output([sys.executable, "-B", folder / "timing.py"], text=True)
        self.assertIn(report.strip(), (folder / "README.md").read_text())
        cases = {k: pairs for _, _, k, pairs in targets.string_inputs()}
        self.assertEqual(len(cases), 24)
        self.assertTrue(all(len(pairs) == 96 and "spare" not in k for k, pairs in cases.items()))
        for i, name in enumerate(("timing.json.gz", "repeat.json.gz", "rebuild.json.gz", "rebuild-repeat.json.gz")):
            rows = json.loads(gzip.decompress((folder / name).read_bytes()))["rows"]
            expected = {peer: values[0] / (batch * rounds)
                        for (block, k, n, arm, peer, batch, rounds), values in rows
                        if (block, k, n, arm) == (0, "owned", 80, "candidate")}
            self.assertEqual(cases["owned 80 B"][24 * i], (expected["pbrs"], expected["prost"]))
        with patch.object(Path, "read_bytes", return_value=(folder / "timing.json.gz").read_bytes()):
            with self.assertRaisesRegex(ValueError, "duplicate run"):
                list(targets.string_inputs())

    def test_indexed_set_pairs_use_typed_c_and_check_wire(self):
        folder = targets.EVIDENCE / "kernel-indexed-set"
        with gzip.open(folder / "timing.json.gz", "rt") as f:
            data = json.load(f)
        cases = {case: pairs for _, _, case, pairs in targets.indexed_set()}
        self.assertEqual(len(cases), 13)
        self.assertEqual({len(pairs) for pairs in cases.values()}, {16})
        for n, op in [(1, "0"), (256, "128"), (2048, "cycle")]:
            raw = {arm: ns / count for (b, size, index, count, arm), (ns, _) in data["rows"]
                   if (b, size, index) == (0, n, op)}
            self.assertEqual(cases[f"fixed64 {n} set {op}"][0], (raw["new"], raw["typed"]))
        data["wire"][0][-1] = "0" * 64
        with patch.object(gzip, "open", return_value=StringIO(json.dumps(data))):
            with self.assertRaisesRegex(ValueError, "wire checks"):
                list(targets.indexed_set())

    def test_view_edits_match_typed_c_for_each_index_and_view_lifetime(self):
        path = targets.EVIDENCE / "kernel-indexed-set/held/timing.json.gz"
        data = json.loads(gzip.decompress(path.read_bytes()))
        repeat = json.loads(gzip.decompress((path.parent / "rebuild" / path.name).read_bytes()))
        cases = {case: pairs for _, _, case, pairs in targets.view_edits()}
        self.assertEqual(len(cases), 4)
        for shape in ("cycle", "fixed"):
            for lifetime in ("held", "fresh"):
                def costs(arm):
                    return [ns / run["edits"] for run in (data, repeat) for s, v, a, ns in run["rows"]
                            if (s, v, a) == (shape, lifetime, arm)]
                pairs = cases[f"fixed64 {shape} {lifetime}"]
                self.assertEqual(len(pairs), 48)
                self.assertEqual(pairs, list(zip(costs("new"), costs("c"), strict=True)))
        data["rows"][0][2] = "other"
        with patch.object(gzip, "decompress", return_value=json.dumps(data)):
            with self.assertRaisesRegex(ValueError, "schedule"):
                list(targets.view_edits())

    def test_overlapping_packed_reads_use_only_the_latest_complete_run(self):
        old, recent = targets.packed_runs()
        rows = list(targets.packed())
        self.assertEqual(len(rows), 22)
        by_case = {name: pairs for _, _, name, pairs in rows}
        for case, (path, sizes) in (("parse256", recent), ("first9", recent), ("read256", old)):
            with gzip.open(path, "rt") as f:
                samples = {k: v for _, _, k, v in targets.setter_pairs(f, sizes, 16, "packed IDs")}
            self.assertEqual(by_case[case], samples[case])

    def test_truncated_kernel_and_repeated_codec_order(self):
        reader = Path.read_text

        def truncate(f):
            return "\n".join(reader(f).splitlines()[:-1]) if f == path else reader(f)

        for name in ("kernel-array-owner/controls/ordinary/timing.jsonl",
                     "kernel-array-owner/controls/bytes/timing.jsonl",
                     "kernel-packed-writes/int64-size/a/peers.jsonl",
                     "kernel-packed-writes/int64-size/repeat/a/peers.jsonl",
                     "kernel-packed-decode/short-tail/timing.jsonl",
                     "kernel-packed-decode/short-tail/widths/timing.jsonl",
                     "kernel-empty-bytes/ordinary/timing.jsonl", "kernel-empty-bytes/ordinary/focus/timing.jsonl",
                     "kernel-empty-bytes/ordinary/wide/timing.jsonl",
                     "kernel-empty-bytes/ordinary/repeat/timing.jsonl",
                     "kernel-empty-bytes/ordinary/short/timing.jsonl",
                     "kernel-empty-bytes/bytes/additional/timing.jsonl",
                     "kernel-empty-bytes/bytes/controls/timing.jsonl",
                     "kernel-empty-bytes/bytes/timing.jsonl", "kernel-empty-bytes/bytes/focus/timing.jsonl"):
            path = targets.EVIDENCE / name
            with self.subTest(path=path), patch.object(Path, "read_text", truncate):
                with self.assertRaisesRegex(ValueError, "shorter than|longer than"):
                    list(targets.kernel())
        first = targets.EVIDENCE / "sx-child-windows/standard/pbrs-first.jsonl"
        with patch.object(Path, "read_text", return_value=first.read_text()):
            with self.assertRaisesRegex(ValueError, "codec order"):
                list(targets.sx())

    def test_fixed_server_pairs_and_whole_stack_are_distinct(self):
        rows = {(title, metric, case): pairs for title, metric, case, pairs in targets.endpoints()}
        fixed = rows["Tonic 0.14.6 · client", "throughput", "plaintext unary fixed tonic"]
        both = rows["Tonic 0.14.6 · both", "throughput", "plaintext unary"]
        server = rows["Tonic 0.14.6 · server", "throughput", "plaintext unary fixed native"]
        for (nt, tt), (nn, control), (head, baseline) in zip(fixed, both, server, strict=True):
            self.assertEqual((nt, tt, nn), (baseline, control, head))
            self.assertNotEqual(nt, nn)

    def test_tables_are_current_and_reject_a_previous_revision(self):
        for flag in ("--summary", "--overview"):
            table = subprocess.check_output([sys.executable, "-B", targets.__file__, flag], text=True)
            self.assertIn(table.strip(), Path("docs/benchmarks/README.md").read_text())
        folder = targets.EVIDENCE / "grpc-endpoints-20261216"
        rpc = run_path(str(folder / "report.py"))
        with self.assertRaisesRegex(ValueError, "wrong source"):
            list(rpc["load"](targets.EVIDENCE / "grpc-endpoints-20261214"))
        tables = StringIO()
        with redirect_stdout(tables):
            rpc["tables"]()
        self.assertIn(tables.getvalue().strip(), (folder / "README.md").read_text())

    def test_fixed32_pairs_include_both_schedules_and_use_elapsed_time(self):
        rows = {case: pairs for _, _, case, pairs in targets.packed_fixed()}
        self.assertEqual(len(rows), 80)
        self.assertTrue(all(len(r) == 16 for r in rows.values()))
        folder = targets.EVIDENCE / "packed-fixed-shared"
        expected = []
        for filename in ("times.csv.gz", "equal.csv.gz"):
            with gzip.open(folder / filename, "rt") as f:
                selected = [r for r in csv.DictReader(f) if r["input"] == "shared"
                            and r["words"] == "16384" and r["runs"] == "1" and r["action"] == "read"]
            def times(arm):
                return [int(r["wall_ns"]) / int(r["iterations"]) for r in selected if r["arm"] == arm]
            expected.extend(zip(times("fast"), times("prost"), strict=True))
        self.assertEqual(rows["shared 16384 words in 1 run(s) read"], expected)

    def test_small_messages_pair_the_updated_build_with_its_own_prost(self):
        folder = targets.EVIDENCE / "typed-serialize-20261216/empty"
        for script, modes, readme in ((folder.parent / "summary.py", [[]], folder.parent / "README.md"),
                                      (folder / "paired.py", [[], ["--slice"]], folder / "README.md")):
            for flags in modes:
                table = subprocess.check_output([sys.executable, "-B", script, *flags], text=True)
                self.assertIn(table.strip(), readme.read_text())
        cases = {case: pairs for _, _, case, pairs in targets.small_messages()}
        self.assertEqual(len(cases), 14)
        self.assertTrue(all(len(pairs) == 48 for pairs in cases.values()))
        for file, index in (("cpu", 0), ("longer", 12)):
            rows = json.loads((folder / (file + ".json")).read_text())["rows"]
            row = next(r for r in rows if r["case"] == "first.empty")
            peers = row["values"]["candidate"]
            self.assertEqual(cases["first.empty"][index],
                             tuple(peers[p][0] / row["n"] for p in ("pbrs", "prost")))

    def test_small_messages_cross_both_orders_and_reject_a_swapped_peer(self):
        folder = targets.EVIDENCE / "typed-serialize-20261216/empty"
        study = run_path(str(folder / "paired.py"))
        _, cases = study["read_file"](folder / "cpu.json")
        for rows in cases.values():
            for start in range(0, len(rows), 4):
                orders = {(tuple(r["values"]), tuple(r["values"]["candidate"])) for r in rows[start:start+4]}
                self.assertEqual(len(orders), 4)
        data = json.loads((folder / "cpu.json").read_text())
        values = data["rows"][0]["values"]
        values["candidate"] = dict(reversed(list(values["candidate"].items())))
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "biased.json"
            path.write_text(json.dumps(data))
            with self.assertRaisesRegex(ValueError, "peer order"):
                study["read_file"](path)

    def test_published_packed_comparison(self):
        table = subprocess.check_output([sys.executable, "-B", targets.__file__, "--packed"], text=True)
        self.assertIn(table.strip(), Path("docs/benchmarks/README.md").read_text())

    def test_array_owner_keeps_both_fresh_parse_schedules_separate(self):
        folder = targets.EVIDENCE / "kernel-array-owner"
        expected = defaultdict(list)
        for name, label, count in (("ordinary", "parse", 21), ("bytes", "bytes and strings", 23)):
            group = label
            for phase in ("run", "repeat"):
                path = folder / phase / name / "timing.jsonl"
                lines = path.read_text().splitlines()
                self.assertEqual(len(lines), count * 24)
                for row in map(json.loads, lines):
                    n = 256 * row["n"]
                    expected[group, row["case"]].append((row["fast"][0] / n, row["upb"][0] / n))
        rows = list(targets.array_owner_parses(include_controls=False))
        self.assertEqual(len(rows), 44)
        self.assertEqual({len(pairs) for _, _, pairs, _ in rows}, {48})
        self.assertEqual({(group, case): pairs for group, case, pairs, _ in rows}, expected)
        complete = list(targets.array_owner_parses(include_controls=True))
        longer = {(group, case) for group, case, pairs, _ in complete if len(pairs) == 72}
        self.assertEqual(longer, {("parse", "scalar"), ("parse", "blob"), ("parse", "empty"),
                                  ("bytes and strings", "empty"), ("bytes and strings", "single")})
        self.assertEqual(sum(len(pairs) for _, _, pairs, _ in complete), 44 * 48 + 5 * 24)

    def test_array_owner_rejects_a_missing_block_or_duplicate_capture(self):
        folder = targets.EVIDENCE / "kernel-array-owner"
        read = Path.read_text
        for name in ("ordinary", "bytes"):
            path = folder / "repeat" / name / "timing.jsonl"
            main = read(folder / "run" / name / "timing.jsonl")
            for invalid in (main, "\n".join(read(path).splitlines()[:-1])):
                with patch.object(Path, "read_text", lambda p: invalid if p == path else read(p)):
                    with self.subTest(name=name), self.assertRaises(ValueError):
                        list(targets.array_owner_parses(include_controls=False))

    def test_payloads_use_two_builds_and_all_additional_pairs(self):
        folder = targets.EVIDENCE / targets.LATEST_KERNEL[1]
        plain = list(targets.payloads(include_controls=False))
        self.assertEqual(len(plain), 2 * (21 + 23 + 13))
        self.assertEqual({len(p) for _, _, p, _ in plain}, {48})
        expected = defaultdict(list)
        for phase in ("first", "repeat", "longer"):
            for mode in ("parse", "clone"):
                for suite in ("numeric", "bytes", "extras"):
                    path = folder / phase / mode / suite / "timing.jsonl"
                    for r in map(json.loads, path.read_text().splitlines()):
                        n = 256 * r["n"]
                        expected[f"{mode} · {suite}", r["case"]].append(
                            (r["fast"][0]/n, r["upb"][0]/n))
        for phase in ("first", "repeat"):
            path = folder / phase / "jemalloc/timing.jsonl"
            for r in map(json.loads, path.read_text().splitlines()):
                n = 256 * r["n"]
                expected["clone · extras", r["case"]].append((r["fast"][0]/n, r["upb"][0]/n))
        actual = {(s, c): p for s, c, p, _ in targets.payloads(include_controls=True)}
        self.assertEqual(expected, actual)
        # Historical and current comparisons must never pool records.
        kernel = list(targets.kernel())
        for rev, name in (("627a9bd", "kernel-neighbor-copies"),
                          ("fed8b67", "kernel-short-payloads"),
                          ("1f71a0b", "kernel-dictionary-clones"),
                          ("80f64fe", "kernel-payload-lifetime"),
                          ("b50394a", "kernel-distinct-payloads"),
                          ("df02f89", "kernel-split-values"),
                          ("fd2a25f", "kernel-independent-bytes"),
                          ("71f38e3", "kernel-byte-payloads")):
            with self.subTest(rev=rev):
                expected_rows = [(f"C upb 35.1 · {s} · {rev}", "CPU", c, p)
                                 for s, c, p, _ in targets.payloads(True, name)]
                self.assertEqual(len(expected_rows), 114)
                self.assertEqual([r for r in kernel if r[0].endswith(" · " + rev)], expected_rows)

    def test_allocator_controls_reject_truncated_or_reused_capture(self):
        folder = targets.EVIDENCE / targets.LATEST_KERNEL[1]
        path = folder / "repeat/jemalloc/timing.jsonl"
        read = Path.read_text
        for invalid in (read(folder / "first/jemalloc/timing.jsonl"),
                        read(folder / "repeat/clone/extras/timing.jsonl"),
                        "\n".join(read(path).splitlines()[:-1])):
            with patch.object(Path, "read_text", lambda p: invalid if p == path else read(p)):
                with self.assertRaises(ValueError):
                    list(targets.payloads(include_controls=True))

    def test_payloads_reject_bad_clocks_duplicates_and_missing_controls(self):
        folder = targets.EVIDENCE / targets.LATEST_KERNEL[1]
        read = Path.read_text
        for phase in ("repeat", "longer"):
            path = folder / phase / "clone/extras/timing.jsonl"
            rows = read(path).splitlines()
            bad = json.loads(rows[0])
            bad["fast"][0] = True
            for invalid in (read(folder / "first/clone/extras/timing.jsonl"),
                            "\n".join(rows[:-1]), "\n".join([json.dumps(bad), *rows[1:]])):
                with patch.object(Path, "read_text", lambda p: invalid if p == path else read(p)):
                    with self.assertRaises(ValueError):
                        list(targets.payloads(include_controls=True))

    def test_published_kernel_comparisons(self):
        tables = subprocess.check_output([sys.executable, "-B", targets.__file__, "--kernel"], text=True)
        published = Path("docs/benchmarks/README.md").read_text()
        self.assertEqual(len(tables.strip().split("\n\n")), 3)
        for table in tables.strip().split("\n\n"):
            self.assertIn(table, published)
        rows = {(name, case): pairs for name, _, case, pairs in targets.kernel()}
        for case, count in (("f6-256", 72), ("varint", 48), ("f4-256", 48), ("mixed-256", 96)):
            self.assertEqual(len(rows["C upb 35.1 · parse · b0aa4ac", case]), count)
        writes = {case: pairs for (label, case), pairs in rows.items()
                  if label == "C upb 35.1 · write"}
        self.assertEqual(set(writes), {"fixed32", "fixed64", "bool", "mixed", "120 mixed-width int64s",
                                       "11 int64s, negative first", "2 wide int64s",
                                       "1 small and 2 wide int64s", "Mixed, one per fixed field"})
        self.assertEqual({len(pairs) for pairs in writes.values()}, {48})
        study = targets.EVIDENCE / "kernel-packed-writes/int64-size"
        main = (study / "a/peers.jsonl").read_text()
        with patch.object(Path, "read_text", return_value=main):
            with self.assertRaisesRegex(ValueError, "duplicate kernel write"):
                list(targets.kernel_writes(include_controls=True))
        peers = main.splitlines() + (study / "repeat/a/peers.jsonl").read_text().splitlines()
        self.assertEqual(writes["bool"], [(r["final"], r["upb"])
                                         for c, _, _, r in map(json.loads, peers) if c == "f6-256"])
        self.assertEqual(writes["120 mixed-width int64s"], [(r["final"], r["upb"])
                                                            for c, _, _, r in map(json.loads, peers) if c == "varint"])
        integers = {case: len(pairs) for (label, case), pairs in rows.items()
                    if label == "C upb 35.1 · packed int64 · a1d77f9"}
        self.assertEqual(len(integers), 24)
        self.assertEqual(sum(integers.values()), 672)
        self.assertEqual(integers["narrow-256"], 24)
        self.assertEqual(integers["negative-first"], 48)
        for case, count in (("b1-0", 48), ("b16-0", 48), ("b1024-0", 48), ("b256-8", 72)):
            self.assertEqual(len(rows["C upb 35.1 · bytes and strings · b0aa4ac", case]), count)

    def test_sx_full_reads_pair_current_p50s_with_prost(self):
        table = subprocess.check_output([sys.executable, "-B", targets.__file__, "--sx-reads"], text=True)
        self.assertIn(table.strip(), Path("docs/benchmarks/README.md").read_text())
        raw = (targets.EVIDENCE / "sx-inline-strings/times.jsonl").read_text().splitlines()
        expected = defaultdict(list)
        for _, shape, op, arms in map(json.loads, raw):
            if shape in ("nested", "large") and op in ("shared-read", "slice-read"):
                expected[f"{shape} {op.split('-')[0]}"].append((arms["trial"][1], arms["prost"][1]))
        rows = list(targets.sx_full_reads())
        self.assertEqual(len(rows), 4)
        self.assertEqual({metric for _, metric, _, _ in rows}, {"p50"})
        self.assertEqual({case: pairs for _, _, case, pairs in rows}, expected)
        with patch.object(Path, "read_text", return_value="\n".join(raw[:-1])):
            with self.assertRaises(ValueError):
                list(targets.sx_full_reads())

    def test_sx_server_uses_matched_throughput_ratios(self):
        table = subprocess.check_output([sys.executable, "-B", targets.__file__, "--sx-server"], text=True)
        self.assertEqual(len(table.strip().splitlines()), 10)
        # Dividing the separate median rates would give 2.262×.
        self.assertIn("TLS · 128 · unary | 90,846 | 40,166 | 1.576×", table)
        self.assertIn(table.strip(), Path("docs/benchmarks/README.md").read_text())

    def test_each_sx_client_table_uses_a_single_fixed_server(self):
        published = Path("docs/benchmarks/README.md").read_text()
        tables = subprocess.check_output([sys.executable, "-B", targets.__file__, "--sx-clients"], text=True)
        self.assertEqual(len(tables.strip().split("\n\n")), 4)
        for table in tables.strip().split("\n\n"):
            self.assertIn(table, published)
        records = list(targets.sx_clients())
        self.assertEqual([v[0] for v in records], ["tonic", "go"])
        for endpoint, folder, reporter, rows in records:
            self.assertEqual({r["impl"] for r in rows.values()}, {endpoint})
            self.assertEqual(len(rows), 88)
            full = StringIO()
            with redirect_stdout(full):
                reporter["report"](rows)
                reporter["diagnostics"](rows)
            self.assertIn(full.getvalue().strip(), (targets.EVIDENCE / folder / "README.md").read_text())
        tonic = (targets.EVIDENCE / "sx-client/one-core.jsonl").read_text()
        with patch.object(Path, "read_text", return_value=tonic), self.assertRaisesRegex(ValueError, "impl=go"):
            list(targets.sx_clients())

    def test_sx_raw_cpu_uses_client_seconds_per_exchange(self):
        costs = {(name, case): pairs for name, metric, case, pairs in targets.sx()
                 if metric == "CPU" and "raw h2" in name}
        self.assertEqual(len(costs), 16)
        for endpoint, _, reporter, rows in targets.sx_clients():
            name = "SX · raw h2 → " + ("Tonic" if endpoint == "tonic" else "grpc-go")
            for case in reporter["CASES"]:
                pairs = costs[name, " ".join(case)]
                self.assertEqual(len(pairs), 3)
                for rep, pair in enumerate(pairs, 1):
                    for driver, cost in zip(("pbrs", "loadgen"), pair, strict=True):
                        row = rows[case, driver, "time", str(rep)]
                        self.assertAlmostEqual(cost * row["calls"] / 1e6, row["loadgen_cpu_s"])

    def test_server_cpu_set_never_includes_the_client(self):
        report = run_path(str(targets.EVIDENCE / "cl-09h/paired.py"))
        cpu_sets = report["cpu_sets"]
        self.assertEqual(cpu_sets("0,1,2", "3"), {0, 1, 2, 3})
        for server, client in (("1,2", "1"), ("0,0", "2"), ("1", "1,2"),
                               ("0,", "1"), ("-1", "2"), ("01", "3")):
            with self.subTest(server=server, client=client), self.assertRaises(ValueError):
                cpu_sets(server, client)
        for study, n in [("cl-09h", "1"), ("cl-09i", "3")]:
            for _, times, counts in targets.sx_unary(study):
                self.assertEqual((len(times), len(counts)), (4, 2))
                for (a, b) in times + counts:
                    self.assertEqual((a["cores"], b["cores"]), (n, n))
                    self.assertEqual((a["client"], b["client"]), ("pbrs", "tonic"))
                    self.assertEqual(a["rep"], b["rep"])

    def test_new_unary_results_use_main_and_exclude_the_held_patch(self):
        folder = targets.EVIDENCE / "cl-09i"
        report = run_path(str(folder / "replay.py"))
        text = StringIO()
        with redirect_stdout(text):
            report["tables"]()
        self.assertIn(text.getvalue().strip(), (folder / "README.md").read_text())
        capture = report["runner"]["read"](folder / "current", expected_tonic=True)
        for case, times, counts in targets.sx_unary("cl-09i"):
            for phase, pairs in (("time", times), ("alloc", counts)):
                expected = zip(capture[*case, phase, "candidate"], capture[*case, phase, "base"], strict=True)
                self.assertEqual(pairs, list(expected))

    def test_unary_followup_keeps_paired_clients_and_profile_rows_separate(self):
        groups = list(targets.sx_unary())
        self.assertEqual(len(groups), 4)
        for case, times, counts in groups:
            self.assertEqual((len(times), len(counts)), (4, 2))
            for phase, pairs in (("time", times), ("alloc", counts)):
                for index, (a, b) in enumerate(pairs, 1):
                    self.assertEqual((a["client"], b["client"]), ("pbrs", "tonic"))
                    for row in (a, b):
                        self.assertEqual((row["transport"], row["load"]), case)
                        self.assertEqual((row["pass"], row["rep"]), (phase, str(index)))
        report = run_path(str(targets.EVIDENCE / "cl-09h/paired.py"))
        with self.assertRaisesRegex(ValueError, "wrong comparison"):
            report["read"](targets.EVIDENCE / "cl-09h/both", expected_tonic=True)

    def test_archive_round_trip(self):
        # Reconstruct every summary count from the unaggregated CLI output.
        groups = defaultdict(list)
        for name, metric, case, _, _, *tallies in report("--cases"):
            groups[name, metric].append([tuple(map(int, text.split("/"))) for text in tallies])
        summary = report()
        self.assertEqual(len(groups), len(summary))
        for name, metric, cases, faster, target, pairs, two, three, pairs2, pairs3 in summary:
            hits = groups[name, metric]
            self.assertEqual(len(hits), int(cases))
            for counts, expected in zip(zip(*hits), (faster, target, two, three), strict=True):
                self.assertEqual(sum(n == d for n, d in counts), int(expected))
            for idx, expected in enumerate((pairs, pairs2, pairs3), 1):
                totals = [sum(col) for col in zip(*(row[idx] for row in hits))]
                self.assertEqual("/".join(map(str, totals)), expected)
        overview = report("--overview")
        self.assertEqual({name for name, _ in groups}, {row[0] for row in overview})
        for name, metric, target, pairs, tail, two, three in overview:
            selected = [r for r in summary if r[0] == name and (metric == "time" or r[1] == metric)]
            self.assertTrue(selected)
            total = sum(int(r[2]) for r in selected)
            for i, actual in ((4, target), (6, two), (7, three)):
                self.assertEqual(actual, f"{sum(int(r[i]) for r in selected)}/{total}")
            # No cross-metric pooling. Each cell contributes only to its own peer and metric.
            pair_counts = [sum(col) for col in zip(*(map(int, r[5].split("/")) for r in selected))]
            self.assertEqual(pairs, "/".join(map(str, pair_counts)))
            p99 = groups.get((name, "p99"))
            if p99:
                self.assertEqual(tail, f"{sum(row[1][0] == row[1][1] for row in p99)}/{total}")
            else:
                self.assertEqual(tail, "—")


if __name__ == "__main__":
    unittest.main()
