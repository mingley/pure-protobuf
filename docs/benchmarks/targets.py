"""Replay the local comparisons in docs/benchmarks/README.md from the repo root."""
import argparse
from collections import defaultdict
import csv
import gzip
import hashlib
from itertools import permutations, product
import json
import math
from pathlib import Path
from runpy import run_path
from statistics import median

EVIDENCE = Path("docs/evidence")
SX = Path("bench/sx")
PROST = "Prost 0.14.4"
LATEST_KERNEL = ("627a9bd", "kernel-neighbor-copies")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def ratios(metric, pairs):
    """Ratios above one always favor pbrs. Pair before taking any summary."""
    result = []
    for ours, peer in pairs:
        require(all(type(x) in (int, float) and math.isfinite(x) and x > 0 for x in (ours, peer)),
                f"invalid {metric} pair")
        value = ours / peer if metric == "throughput" else peer / ours
        require(math.isfinite(value) and value > 0, "invalid ratio")
        result.append(value)
    require(result, "empty comparison")
    return result


def prost():
    folder = EVIDENCE / "readme-20261214"
    codec = run_path("tonic-bench/summary.py")
    meta = json.loads((folder / "build-and-runs.json").read_text())
    require(meta["commit"].startswith("754d694"), "unexpected survey revision")
    runs = []
    for n, job in zip(range(1, 4), meta["processes"], strict=True):
        raw = gzip.decompress((folder / f"raw-{n}.json.gz").read_bytes())
        require(n == job["repeat"] and hashlib.sha256(raw).hexdigest() == job["raw_sha256"],
                "survey integrity check failed")
        data = codec["read_report"](raw.decode())
        require(data["allocation_counts"] is False and data["pbrs_prost_encode_output"] == "owned"
                and data["pbrs_prost_mutation_output"] == "reused", "changed output contract")
        rows = {(r["name"], r["detail"]): r for r in data["rows"]}
        require(len(rows) == len(data["rows"]) == 32 and sum(not k[1] for k in rows) == 28
                and (not runs or rows.keys() == runs[0].keys()), "incomplete Prost survey")
        runs.append(rows)
    for op, title in {**codec["OPERATIONS"], "mutated_enc": "Mutation + reuse"}.items():
        for key in runs[0]:
            if bool(key[1]) == (op == "mutated_enc"):
                pairs = [[codec["sample_median"](run[key], f"{impl}_{op}") for impl in ("pbrs", "prost")]
                         for run in runs]
                suite = f"{PROST} · mutation" if key[1] else PROST
                yield suite, title, " ".join(key).strip(), pairs


def setter_pairs(samples, cases, blocks, suite):
    counts = {}
    for row in csv.DictReader(samples):
        if row["mode"] != "cpu" or row["variant"] != "new":
            continue
        case, block, peer = row["case"], int(row["block"]), row["peer"]
        key = (case, block, peer)
        require(key not in counts and block in range(blocks) and peer in ("pbrs", "prost")
                and cases.get(case) == int(row["iters"]), f"unexpected {suite} comparison")
        counts[key] = int(row["cpu_ns"])
    require(len(counts) == len(cases) * blocks * 2, f"incomplete {suite} comparisons")
    for case in cases:
        pairs = [(counts[case, b, "pbrs"], counts[case, b, "prost"]) for b in range(blocks)]
        yield f"{PROST} · {suite}", "CPU", case, pairs


def setters():
    folder = EVIDENCE / "child-setters"
    with (folder / "samples.csv").open() as f:
        yield from setter_pairs(f, run_path(str(folder / "capture.py"))["cases"], 8, "nested")
    yield from packed()


def packed_fixed():
    """One generated fixed32 field. Keep the independent survey separate."""
    folder = EVIDENCE / "packed-fixed-shared"
    study = run_path(str(folder / "compare.py"))
    first, equal = [study["checked"](folder, mode)[0] for mode in (False, True)]
    require(first != equal, "reused fixed32 run")
    for c in study["CASES"]:
        source, (words, parts), action = c
        case = f"{source} {words} words in {parts} run(s) {action}"
        pairs = [(ours[1], peer[1]) for rows in (first, equal)
                 for ours, peer in zip(rows[c, "fast"], rows[c, "prost"], strict=True)]
        yield f"{PROST} · fixed32", "Time", case, pairs


def small_messages():
    measured = run_path(str(EVIDENCE / "typed-serialize-20261216/empty/paired.py"))["measured"]
    for name, rows in measured().items():
        # Compare the two peers in the same executable. The old build is a separate control.
        yield f"{PROST} · small messages", "CPU", name, [(new, prost) for _, new, prost in rows]


def string_inputs():
    study = run_path(str(EVIDENCE / "owned-string-inputs/timing.py"))
    for (kind, size), rows in study["combined"]().items():
        # Spare capacity is deliberately released by pbrs and retained by Prost.
        if kind != "spare":
            pairs = [(new, peer) for _, _, new, peer in rows]
            yield f"{PROST} · string setters", "CPU", f"{kind} {size} B", pairs


def packed_runs():
    suite = EVIDENCE / "packed-split-20261216"
    old = run_path(str(suite / "common.py"))["measure"].CASES
    recent = EVIDENCE / "packed-first-write-20261216"
    sizes = run_path(str(recent / "times.py"))["CASES"]
    require(len(old.keys() | sizes.keys()) == 22 and len(sizes) == 14, "changed packed workloads")
    return ((EVIDENCE / "packed-push-20261216/paired.csv.gz", old),
            (recent / "refined/paired.csv.gz", sizes))


def packed():
    # Validate both runs in full. Use only the latest complete pairs per case.
    current = {}
    for path, sizes in packed_runs():
        with gzip.open(path, "rt") as f:
            for row in setter_pairs(f, sizes, 16, "packed IDs"):
                current[row[2]] = row
    yield from current.values()


def packed_table():
    """Use the same population for the headline table and the per-case targets."""
    sizes = {k: n for _, run in packed_runs() for k, n in run.items()}
    data = {case: pairs for _, _, case, pairs in packed()}
    print("| Operation | pbrs ns | Prost ns | Prost / pbrs |")
    print("| --- | ---: | ---: | ---: |")
    for case, label in (("parse256", "Parse 256 IDs and drop"),
                        ("read256", "Parse and sum all 256 IDs"),
                        ("constset256", "Build 256 IDs from a constant range"),
                        ("constset16", "Build 16 IDs from a constant range"),
                        ("push1", "Push one ID into a fresh message"),
                        ("first9", "Build and serialize 9 IDs"),
                        ("first16", "Build and serialize 16 IDs")):
        samples = data[case]
        a, b = (median(series) / sizes[case] for series in zip(*samples, strict=True))
        faster = "**{:.2f}**"
        regular = "{:.2f}"
        ours = (faster if a < b else regular).format(a)
        peer = (faster if b < a else regular).format(b)
        ratio = median(ratios("CPU", samples))
        print(f"| {label} | {ours} | {peer} | {ratio:.2f}× |")


def kernel_parses(include_controls):
    reader = run_path(str(EVIDENCE / "kernel-packed-decode/timing.py"))
    strings = run_path(str(EVIDENCE / "kernel-empty-bytes/repeat.py"))
    for name, label, sizes, focus in (
        ("ordinary", "parse", reader["SIZES"], reader["FOCUS"]),
        ("bytes", "bytes and strings", strings["timing"].SIZES, strings["FOCUS"]),
    ):
        folder = EVIDENCE / "kernel-empty-bytes" / name
        runs = reader["read"](folder, sizes)
        if include_controls:
            runs += reader["read"](folder / "focus", {k: sizes[k] for k in focus})
            for scope in ("controls", "additional", "short"):
                sub = folder / scope
                batches = json.loads((sub / "sizes.json").read_text())
                scale = 3 if scope == "short" else 4
                require(all(n == scale * sizes[k] for k, n in batches.items()), "changed kernel batch")
                runs += reader["read"](sub, batches)
            if name == "ordinary":
                wide = {k: 384 for k in ("f4-256", "f5-256", "f16-256", "f2048-256")}
                for scope in ("wide", "repeat"):
                    runs += reader["read"](folder / scope, wide)
            require(len(runs) == (1104 if name == "ordinary" else 1080), "missing kernel controls")
        yield from parse_pairs(label, runs)

    # Compare the new integer profiles separately from the original broad
    # parse campaign. Four matching shapes were repeated in the full run.
    folder = EVIDENCE / "kernel-packed-decode/short-tail"
    sizes = run_path(str(folder / "widths.py"))["sizes"](reader["SIZES"])
    runs = reader["read"](folder / "widths", sizes)
    if include_controls:
        full = reader["read"](folder, reader["SIZES"])
        runs += [row for row in full if row["case"] in sizes]
        require(len(runs) == 672, "missing packed integer controls")
    yield from parse_pairs("packed int64", runs)


def parse_pairs(label, runs):
    by_case = defaultdict(list)
    for row in runs:
        by_case[row["case"]].append(row)
    for case, rows in by_case.items():
        # Normalize longer blocks per operation before pooling them.
        def ns(row, arm):
            return row[arm][0] / (256 * row["n"])
        pairs = [(ns(r, "fast"), ns(r, "upb")) for r in rows]
        yield label, case, pairs, median(ns(r, "base") for r in rows)


def array_owner_parses(include_controls):
    """Keep both fresh-parse captures separate from the earlier parser controls."""
    folder = EVIDENCE / "kernel-array-owner"
    reader = run_path(str(EVIDENCE / "kernel-packed-decode/timing.py"))
    strings = run_path(str(EVIDENCE / "kernel-byte-headers/bytes_timing.py"))["timing"].SIZES
    for name, label, sizes in (("ordinary", "parse", reader["SIZES"]),
                               ("bytes", "bytes and strings", strings)):
        main, repeat = (reader["read"](folder / phase / name, sizes) for phase in ("run", "repeat"))
        require(main != repeat, f"duplicate array owner capture for {name}")
        rows = main + repeat
        require(all(type(r["n"]) is int and all(type(v) is int for arm in reader["ARMS"] for v in r[arm])
                    for r in rows), f"invalid array owner counters for {name}")
        if include_controls:
            keys = ("scalar", "empty", "blob") if name == "ordinary" else ("single", "empty")
            longer = {k: 4 * n for k, n in sizes.items() if k in keys}
            rows += reader["read"](folder / "controls" / name, longer)
        yield from parse_pairs(label, rows)


def payloads(include_controls, folder=LATEST_KERNEL[1]):
    """Combine the two fresh builds and optionally include longer and allocator controls."""
    reader = run_path(str(EVIDENCE / "kernel-byte-payloads/table.py"))
    folder = EVIDENCE / folder
    extra = {}
    if include_controls:
        extra = {(mode, suite): data for mode, suite, _, data in reader["controls"](folder)}
        if folder.name in ("kernel-distinct-payloads", "kernel-payload-lifetime",
                           "kernel-dictionary-clones", "kernel-short-payloads", "kernel-neighbor-copies"):
            allocator = run_path(str(EVIDENCE / "kernel-distinct-payloads/allocator.py"))
            extra["clone", "extras"] += allocator["extra"](folder)
    for mode, suite, _, rows in reader["captures"](folder):
        rows += extra.get((mode, suite), [])
        yield from parse_pairs(f"{mode} · {suite}", rows)


def kernel_writes(include_controls):
    folder = EVIDENCE / "kernel-packed-writes"
    harness = run_path(str(folder / "varints/timing.py"))
    main = folder / "int64-size"
    runs = [harness["read"](main / "a/peers.jsonl", True)]
    if include_controls:
        repeat = harness["read"](main / "repeat/a/peers.jsonl", True)
        require(repeat != runs[0], "duplicate kernel write capture")
        runs.append(repeat)
    labels = {
        "f2-256": "fixed32", "f3-256": "fixed64", "f6-256": "bool", "mixed-256": "mixed",
        "varint": "120 mixed-width int64s", "negative-first": "11 int64s, negative first",
        "long-pair": "2 wide int64s", "small-long-pair": "1 small and 2 wide int64s",
        "mixed-1": "Mixed, one per fixed field",
    }
    require(labels.keys() == harness["PEERS"].keys(), "unexpected C upb cases")
    for name, label in labels.items():
        pairs = [(r["final"], r["upb"]) for run in runs for r in run[name, "cpu"]]
        yield name, label, pairs, harness["PEERS"][name]


def indexed_set():
    reader = run_path(str(EVIDENCE / "kernel-indexed-set/timing.py"))
    costs = reader["measured"]()
    for n, op in reader["EDITS"]:
        # A checked typed pointer is the closer peer to a generated fixed64 accessor.
        pairs = [(row["new"], row["typed"]) for row in costs[n, op]]
        yield "C upb 35.1 · indexed set", "CPU", f"fixed64 {n} set {op}", pairs


def view_edits():
    study = run_path(str(EVIDENCE / "kernel-indexed-set/held/timing.py"))
    first = study["measured"]()
    repeat = study["measured"](study["HERE"] / "rebuild")
    for (shape, view), rows in first.items():
        pairs = [(row["new"] / study["N"], row["c"] / study["N"])
                 for row in rows + repeat[shape, view]]
        yield "C upb 35.1 · mutable views", "CPU", f"fixed64 {shape} {view}", pairs


def kernel():
    for revision, folder in (LATEST_KERNEL,
                             ("fed8b67", "kernel-short-payloads"),
                             ("1f71a0b", "kernel-dictionary-clones"),
                             ("80f64fe", "kernel-payload-lifetime"),
                             ("b50394a", "kernel-distinct-payloads"),
                             ("df02f89", "kernel-split-values"),
                             ("fd2a25f", "kernel-independent-bytes"),
                             ("71f38e3", "kernel-byte-payloads")):
        for label, case, pairs, _ in payloads(include_controls=True, folder=folder):
            yield f"C upb 35.1 · {label} · {revision}", "CPU", case, pairs
    for label, case, pairs, _ in array_owner_parses(include_controls=True):
        yield f"C upb 35.1 · {label} · df454c0", "CPU", case, pairs
    for label, case, pairs, _ in kernel_parses(include_controls=True):
        revision = "a1d77f9" if label == "packed int64" else "b0aa4ac"
        yield f"C upb 35.1 · {label} · {revision}", "CPU", case, pairs
    for _, label, pairs, _ in kernel_writes(include_controls=True):
        yield "C upb 35.1 · write", "CPU", label, pairs
    yield from indexed_set()
    yield from view_edits()


def kernel_tables():
    def compare(pairs, count):
        ours, peer = (median(col) / count for col in zip(*pairs, strict=True))
        ratio = median(ratios("CPU", pairs))
        return f"{ours:,.0f}", f"{peer:,.0f}", f"{ratio:.2f}×"

    # Keep table medians on the full run. Coverage includes every control.
    parses = {(suite, name): (compare(pairs, 1), base)
              for suite, name, pairs, base in kernel_parses(include_controls=False)
              if suite == "packed int64"}
    parses.update({(suite, name): (compare(pairs, 1), base)
                   for suite, name, pairs, base in payloads(include_controls=False)})
    print("| Packed input | Parse pbrs / C | Parse ratio | Write pbrs / C | Write ratio |")
    print("| --- | ---: | ---: | ---: | ---: |")
    for name, kind, pairs, count in kernel_writes(include_controls=False):
        label = {"fixed32": "256 fixed32", "fixed64": "256 fixed64",
                 "bool": "256 booleans", "mixed": "Mixed, 256 per fixed field"}.get(kind, kind)
        (a, b, read), _ = parses["parse · numeric", name]
        c, d, write = compare(pairs, count)
        print(f"| {label} | {a} / {b} | {read} | {c} / {d} | {write} |")
    print()
    print("| Fresh parse and drop | Earlier Rust ns | pbrs ns | C upb ns | C / pbrs CPU |")
    print("| --- | ---: | ---: | ---: | ---: |")
    for name, label in (("narrow-16", "16 one-byte int64s"), ("narrow-64", "64 one-byte int64s"),
                        ("narrow-256", "256 one-byte int64s")):
        (a, b, read), base = parses["packed int64", name]
        print(f"| {label} | {base:,.0f} | {a} | {b} | {read} |")
    for name, label in (("b1-0", "1 empty byte string"), ("b16-0", "16 empty byte strings"),
                        ("b1024-0", "1,024 empty byte strings"), ("b32-8", "32 × 8 B, 26 distinct"),
                        ("b256-8", "256 × 8 B, 26 distinct"), ("b1024-8", "1,024 × 8 B, 26 distinct"),
                        ("s8-12", "8 × 12 B strings")):
        (a, b, read), base = parses["parse · bytes", name]
        print(f"| {label} | {base:,.0f} | {a} | {b} | {read} |")
    for name, label in (("unique1024", "1,024 × 8 B, all distinct"),
                        ("draw16", "1,024 × 8 B, draws from 16 labels"),
                        ("draw32", "1,024 × 8 B, draws from 32 labels"),
                        ("split1024", "1,024 values, every eighth empty"),
                        ("labels16", "1,024 strings, 16 distinct")):
        (a, b, read), base = parses["parse · extras", name]
        print(f"| {label} | {base:,.0f} | {a} | {b} | {read} |")
    print()
    print("| Deep clone and drop | Earlier Rust ns | pbrs ns | C upb ns | C / pbrs CPU |")
    print("| --- | ---: | ---: | ---: | ---: |")
    for suite, name, label in (
        ("numeric", "f2-1", "1 fixed32"),
        ("numeric", "f2-256", "256 fixed32"),
        ("numeric", "f3-256", "256 fixed64"),
        ("numeric", "f6-256", "256 booleans"),
        ("numeric", "mixed-256", "Mixed, 256 per fixed field"),
        ("bytes", "b1-0", "1 empty byte string"),
        ("bytes", "b1-8", "1 × 8 B"),
        ("bytes", "b1024-0", "1,024 empty byte strings"),
        ("bytes", "b256-8", "256 × 8 B, 26 distinct"),
        ("bytes", "b1024-8", "1,024 × 8 B, 26 distinct"),
        ("extras", "unique256", "256 × 8 B, all distinct"),
        ("extras", "unique1024", "1,024 × 8 B, all distinct"),
        ("extras", "draw16", "1,024 × 8 B, draws from 16 labels"),
        ("extras", "draw32", "1,024 × 8 B, draws from 32 labels"),
        ("extras", "pairs1024", "1,024 × 8 B, 512 adjacent pairs"),
        ("extras", "split1024", "1,024 values, every eighth empty"),
        ("extras", "labels16", "1,024 strings, 16 distinct"),
    ):
        (a, b, clone), base = parses[f"clone · {suite}", name]
        print(f"| {label} | {base:,.0f} | {a} | {b} | {clone} |")


def reflection():
    folder = EVIDENCE / "reflection-json-keys"
    blocks = []
    keys = None
    for path in (folder, folder / "repeat"):
        data = json.loads(gzip.decompress((path / "data.json.gz").read_bytes()))
        require(data["sources"][0].startswith("d42169f"), "unexpected reflection revision")
        out = data["outcomes"]
        valid = {k for k, v in out["before"].items() if v == out["peer"][k] != "err"}
        require(len(out["before"]) == 89 and len(valid) == 76 and (keys is None or keys == valid),
                "changed comparable outputs")
        keys = valid
        trial, = data["trials"]
        for block, order in zip(trial["blocks"], permutations(("before", "after", "peer")), strict=True):
            reads = block["reads"]
            require(tuple(reads) == order and reads["peer"].keys() == keys, "changed reader schedule")
            blocks.append(reads)
    for case in sorted(keys):
        for metric, idx in (("CPU", 1), ("p50", 3), ("p99", 4)):
            pairs = []
            for block in blocks:
                a, b = (block[arm][case] for arm in ("before", "peer"))
                require(a[0] == b[0] == 16384 and 0 < a[3] <= a[4] and 0 < b[3] <= b[4],
                        "invalid reflection sample")
                pairs.append((a[idx], b[idx]))
            yield "prost-reflect 0.16.5", metric, case, pairs


def rpc_pairs(group, name, rows, cpu=None, sx=False):
    fields = {"throughput": "calls_per_s" if sx else "qps"}
    fields.update({q: q + ("_us" if sx else "_ns") for q in ("p50", "p99")})
    if cpu:
        fields["CPU"] = cpu + ("_cpu_us_per_call" if sx else "_cpu_s")
    for metric, field in fields.items():
        yield group, metric, name, [(a[field], b[field]) for a, b in rows]


def endpoints():
    report = run_path(str(EVIDENCE / "grpc-endpoints-20261216/report.py"))
    for mode, records, _ in report["load"]():
        for shape in ("unary", "server_stream"):
            for side, fixed in [*product(("client", "server"), ("tonic", "native")), ("both", None)]:
                label = f"{mode} {shape}" + (f" fixed {fixed}" if fixed else "")
                pairs = []
                for block in range(1, 5):
                    group = []
                    for arm in ("native", "tonic"):
                        client = fixed if side == "server" else arm
                        server = fixed if side == "client" else arm
                        group.append(records[block, shape, client, server, 16384])
                    pairs.append(group)
                yield from rpc_pairs(f"Tonic 0.14.6 · {side}", label, pairs, side if fixed else None)


def sx_full_reads():
    """Keep full reads separate from SX's standard parse-and-drop batches."""
    folder = EVIDENCE / "sx-inline-strings"
    runs = run_path(str(folder / "check.py"))["m"].timings(folder)
    for shape, source in product(("nested", "large"), ("shared", "slice")):
        # The replay checks all six driver orders. Follow-ups compare pbrs builds only.
        rows = runs[shape, source + "-read"]
        pairs = [(r["trial"][1], r["prost"][1]) for r in rows]
        require(len(pairs) == 6, "incomplete SX full reads")
        yield "SX · Prost 0.14.6 · full reads", "p50", f"{shape} {source}", pairs


def sx_read_table():
    print("| Parse and read | pbrs | Prost 0.14.6 | Ratio |")
    print("| --- | ---: | ---: | ---: |")
    for _, _, case, pairs in sx_full_reads():
        shape, source = case.split()
        label = "shared input" if source == "shared" else "slice"
        ratio = median(ratios("p50", pairs))
        a, b = map(median, zip(*pairs, strict=True))
        times = f"{a / 1000:.1f} µs | {b / 1000:.1f} µs" if shape == "large" else f"{a:g} ns | {b:g} ns"
        print(f"| {shape.title()} · {label} | {times} | {ratio:.2f}× |")


def sx_server_rows():
    server = run_path(str(SX / "server/report.py"))
    rows = server["read"]((EVIDENCE / "sx-server/one-core.jsonl").read_text().splitlines())
    # Validate the complete schedule. Score only the three matched timing repeats.
    for key, a, b, *_ in server["report"](rows, ["1"]):
        pairs = [[rows[(*key, p, "time", rep)] for p in ("pbrs", "tonic")] for rep in ("1", "2", "3")]
        yield key[1:], a, b, pairs


def sx_server_table():
    print("| [Server workload](../evidence/sx-server/one-core.jsonl) | pbrs/s | Tonic/s | Paired median | Paired range | Wins | p99 µs |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for (mode, _, kind), a, b, pairs in sx_server_rows():
        label = f"{'TLS' if mode == 'tls' else mode} · {a['in_flight']} · {kind}"
        paired = ratios("throughput", [(p["calls_per_s"], t["calls_per_s"]) for p, t in pairs])
        print(f"| {label} | {a['calls_per_s']:,.0f} | {b['calls_per_s']:,.0f} | "
              f"{median(paired):.3f}× | {min(paired):.3f}–{max(paired):.3f}× | "
              f"{sum(x > 1 for x in paired)}/3 | {a['p99_us']:,.1f} / {b['p99_us']:,.1f} |")


def sx_clients():
    """Each archive has one fixed server and its own matching client triplets."""
    report = run_path(str(SX / "client/report.py"))
    for endpoint, folder in (("tonic", "sx-client"), ("go", "sx-client-go")):
        sample = EVIDENCE / folder / "one-core.jsonl"
        rows = report["read"](list(map(json.loads, sample.read_text().splitlines())), endpoint)
        yield endpoint, folder, report, rows


UNARY = {"cl-09h": "unary follow-up", "cl-09i": "three server cores"}


def sx_unary(study="cl-09h"):
    """Keep old and new comparisons separate. The server CPU sets differ."""
    report = run_path(str(EVIDENCE / "cl-09h/paired.py"))
    if study == "cl-09i":
        data = run_path(str(EVIDENCE / study / "replay.py"))["load"]()["current"]
    else:
        require(study == "cl-09h", "unknown client comparison")
        data = report["read"](EVIDENCE / study / "tonic", expected_tonic=True)
    for case in report["CASES"]:
        def pairs(phase):
            return list(zip(data[*case, phase, "candidate"], data[*case, phase, "base"], strict=True))
        yield case, pairs("time"), pairs("alloc")


def sx_client_tables():
    for endpoint, folder, report, rows in sx_clients():
        print(f"| [Client workload](../evidence/{folder}/one-core.jsonl) | pbrs/s | Tonic/s | Raw h2/s "
              "| Paired median vs. Tonic | Paired range | Wins | p99 µs |")
        print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
        for case in report["CASES"]:
            a, b, raw = (report["median"](rows, case, name) for name in report["CLIENTS"])
            mode, _, kind = case
            label = f"{'TLS' if mode == 'tls' else mode} · {a['in_flight']} · {kind}"
            rates = [r["calls_per_s"] for r in (a, b, raw)]
            paired = ratios("throughput", [(rows[case, "pbrs", "time", rep]["calls_per_s"],
                                             rows[case, "tonic", "time", rep]["calls_per_s"])
                                            for rep in ("1", "2", "3")])
            print(f"| {label} | {rates[0]:,.0f} | {rates[1]:,.0f} | {rates[2]:,.0f} | "
                  f"{median(paired):.3f}× | {min(paired):.3f}–{max(paired):.3f}× | "
                  f"{sum(x > 1 for x in paired)}/3 | {a['p99_us']:,.2f} / {b['p99_us']:,.2f} |")
        print()

    for study in UNARY:
        if study != "cl-09h":
            print()
        unary_table(study)


def unary_table(study):
    source = "current" if study == "cl-09i" else "tonic"
    print(f"| [SX unary](../evidence/{study}/{source}/rows.jsonl) | pbrs/s | Tonic/s | Paired rate "
          "| Wins | p99 µs | CPU µs/RPC | Allocations/RPC |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for (mode, _), runs, counts in sx_unary(study):
        def medians(rows, key, spec):
            return [format(median(row[key] for row in arm), spec) for arm in zip(*rows, strict=True)]
        label = f"{'TLS' if mode == 'tls' else mode} · {runs[0][0]['in_flight']}"
        a, b = medians(runs, "calls_per_s", ",.0f")
        paired = ratios("throughput", [(x["calls_per_s"], y["calls_per_s"]) for x, y in runs])
        costs = [" / ".join(medians(rows, key, ",.2f")) for rows, key in (
            (runs, "p99_us"), (runs, "client_cpu_us_per_call"), (counts, "client_allocs_per_call"))]
        print(f"| {label} | {a} | {b} | {median(paired):.3f}× | {sum(v > 1 for v in paired)}/{len(paired)} "
              f"| {' | '.join(costs)} |")


def sx():
    codec = run_path(str(SX / "report.py"))
    folder = EVIDENCE / "sx-child-windows/standard"
    runs = []
    for first in ("pbrs", "prost"):
        lines = (folder / f"{first}-first.jsonl").read_text().splitlines()
        for rep in codec["REPS"]:
            order = [r["impl"] for r in map(json.loads, lines) if r["rep"] == rep]
            require(len(order) == 20 and order[:10] == [first] * 10, "unexpected SX codec order")
        runs.append(codec["read"](lines, "rust"))
    for shape, op, _ in codec["cells"]("rust"):
        pairs = [[run[shape, op, impl, rep] for impl in ("pbrs", "prost")]
                 for run in runs for rep in codec["REPS"]]
        yield "SX · Prost 0.14.6", "Time", f"{shape} {op}", pairs

    yield from sx_full_reads()

    for case, _, _, pairs in sx_server_rows():
        yield from rpc_pairs("SX · Tonic 0.14.9 server", " ".join(case), pairs, "server", sx=True)

    for endpoint, _, client, cli in sx_clients():
        server_name = {"go": "grpc-go", "tonic": "Tonic"}[endpoint]
        for case in client["CASES"]:
            for peer, title in (("tonic", "Tonic 0.14.9 client"), ("loadgen", "raw h2")):
                pairs = [[cli[case, p, "time", rep] for p in ("pbrs", peer)] for rep in codec["REPS"]]
                group = f"SX · {title} → {server_name}"
                yield from rpc_pairs(group, " ".join(case), pairs, "client" if peer == "tonic" else None, sx=True)
                if peer == "loadgen":
                    # Raw h2 publishes process CPU seconds and successful exchanges.
                    yield group, "CPU", " ".join(case), [
                        (a["client_cpu_us_per_call"], b["loadgen_cpu_s"] * 1e6 / b["calls"])
                        for a, b in pairs
                    ]

    for study, description in UNARY.items():
        for case, pairs, _ in sx_unary(study):
            yield from rpc_pairs(f"SX · Tonic 0.14.9 → grpc-go · {description}", " ".join(case),
                                 pairs, "client", sx=True)


def scores():
    result = defaultdict(dict)
    for suite in (prost, setters, packed_fixed, small_messages, string_inputs, kernel,
                  reflection, endpoints, sx):
        for title, metric, case, pairs in suite():
            group = result[title, metric]
            require(case not in group, f"duplicate case {case}")
            group[case] = ratios(metric, pairs)
    return result


TARGET = 1.5


def hits(values, threshold):
    return f"{sum(v >= threshold for v in values)}/{len(values)}"


def summary(results):
    """Count each workload once, using its weakest repeat and all applicable controls."""
    print("| Comparison | Measure | Cases at target |")
    print("| --- | --- | ---: |")

    def row(label, anchor, measure, groups):
        floors = [min(pairs) for cases in groups for pairs in cases.values()]
        require(floors, f"missing {label} {measure}")
        print(f"| [{label}](#{anchor}) | {measure} | {hits(floors, TARGET)} |")

    for op, measure in (("parse", "Parse CPU"), ("clone", "Deep clone CPU")):
        groups = [results[f"C upb 35.1 · {op} · {suite} · {LATEST_KERNEL[0]}", "CPU"]
                  for suite in ("numeric", "bytes", "extras")]
        row("Google kernel vs C upb 35.1", "google-wire-kernel", measure, groups)
    row(f"Rust bindings vs {PROST}", "generated-rust", "Time",
        [cases for (title, _), cases in results.items() if title == PROST])
    row(f"Packed fixed32 vs {PROST}", "packed-fixed32", "Time",
        [results[f"{PROST} · fixed32", "Time"]])
    for side in ("server", "client"):
        row(f"{side.title()} vs Tonic 0.14.6", "grpc-with-the-same-codec", "Throughput",
            [results[f"Tonic 0.14.6 · {side}", "throughput"]])
    row("SX vs Prost 0.14.6", "sx-workloads", "Time", [results["SX · Prost 0.14.6", "Time"]])


def overview(results):
    print("| Comparison | Measure | ≥1.5× every repeat | ≥1.5× pairs | p99 ≤ ⅔ every repeat "
          "| ≥2× every repeat | ≥3× every repeat |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: |")
    for title in dict.fromkeys(t for t, _ in results):
        metrics = {m: cases for (t, m), cases in results.items() if t == title}
        key = next((m for m in ("throughput", "p50", "CPU") if m in metrics), None)
        groups = [metrics[key]] if key else metrics.values()
        values = [pairs for cases in groups for pairs in cases.values()]
        floors = list(map(min, values))
        pairs = [v for row in values for v in row]
        tails = hits(list(map(min, metrics["p99"].values())), TARGET) if "p99" in metrics else "—"
        print(f"| {title} | {key or 'time'} | {hits(floors, TARGET)} | {hits(pairs, TARGET)} | "
              f"{tails} | {hits(floors, 2)} | {hits(floors, 3)} |")


def table(results, details):
    if details:
        print("| Peer | Metric | Case | Paired median | Range | Faster pairs | ≥1.5× pairs | ≥2× pairs | ≥3× pairs |")
        print("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    else:
        print("| Peer | Metric | Cases | Faster in all | ≥1.5× in all | ≥1.5× pairs "
              "| ≥2× in all | ≥3× in all | ≥2× pairs | ≥3× pairs |")
        print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for (title, metric), cases in results.items():
        if details:
            for case, values in sorted(cases.items(), key=lambda item: min(item[1])):
                print(f"| {title} | {metric} | {case} | {median(values):.3f}× | "
                      f"{min(values):.3f}–{max(values):.3f}× | {sum(r > 1 for r in values)}/{len(values)} "
                      f"| {hits(values, TARGET)} | {hits(values, 2)} | {hits(values, 3)} |")
        else:
            floors = [min(values) for values in cases.values()]
            pairs = [r for values in cases.values() for r in values]
            print(f"| {title} | {metric} | {len(cases)} | {sum(r > 1 for r in floors)} | "
                  f"{sum(r >= TARGET for r in floors)} | {hits(pairs, TARGET)} | "
                  f"{sum(r >= 2 for r in floors)} | {sum(r >= 3 for r in floors)} | "
                  f"{hits(pairs, 2)} | {hits(pairs, 3)} |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    view = parser.add_mutually_exclusive_group()
    view.add_argument("--cases", action="store_true", help="include every case, worst repeat first")
    view.add_argument("--summary", action="store_true", help="headline target counts for current builds")
    view.add_argument("--overview", action="store_true", help="compact Markdown for the benchmark overview")
    view.add_argument("--packed", action="store_true", help="packed ID timings and paired CPU ratios")
    view.add_argument("--kernel", action="store_true", help="Google-generated Rust and C upb CPU tables")
    view.add_argument("--sx-reads", action="store_true", help="SX parse-and-read p50s by input type")
    view.add_argument("--sx-server", action="store_true", help="SX server table with matched repeats")
    view.add_argument("--sx-clients", action="store_true", help="SX client tables by fixed server")
    args = parser.parse_args()
    if args.sx_reads:
        sx_read_table()
        raise SystemExit
    if args.sx_server:
        sx_server_table()
        raise SystemExit
    if args.sx_clients:
        sx_client_tables()
        raise SystemExit
    if args.packed:
        packed_table()
        raise SystemExit
    if args.kernel:
        kernel_tables()
        raise SystemExit
    results = scores()
    if args.summary:
        summary(results)
        raise SystemExit
    print("Local results only. Throughput uses pbrs / peer. Time, latency and CPU use peer / pbrs.")
    print("The target is 1.5× in every repeat before rounding. Pair counts show individual repeats.")
    print("RPC p99 uses each endpoint's achieved rate. Equal-load latency, throughput at a shared p99 limit "
          "and independent-host qualification remain open.\n")
    if args.overview:
        overview(results)
        survey = [row for (title, _), cases in results.items() if title == PROST for row in cases.values()]
        counts = [hits(col, TARGET) for col in zip(*survey, strict=True)]
        print(f"\nIn the three owned-output runs, {counts[0]}, {counts[1]} and {counts[2]} comparisons reached {TARGET}×.")
    else:
        table(results, args.cases)
