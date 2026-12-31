#!/usr/bin/env python3
"""Draw the benchmark charts and fill the marked tables and sentences from the raw samples.

charts.py           write charts/*.svg and the marked tables in the Markdown pages
charts.py --check   fail if a committed chart or table differs from the data

Every ratio is a median of ratios taken within a block, as in bench/tables.py.
Needs only the Python standard library.
"""
import argparse
import csv
import gzip
import json
import math
import re
import sys
from collections import defaultdict
from pathlib import Path
from statistics import median
from xml.sax.saxutils import escape

HERE = Path(__file__).resolve().parent
EVIDENCE = HERE.parent / "evidence"
OUT = HERE / "charts"

# Validated for color vision deficiency and contrast on both surfaces. Blue
# always means pbrs is ahead and red means it is behind.
THEMES = {
    "": dict(surface="#ffffff", ink="#191919", muted="#666666", grid="#e7e7e7",
             axis="#c2c2c2", ahead="#257de0", behind="#ec4647", peer="#8c8c8c"),
    "-dark": dict(surface="#0d1117", ink="#efefef", muted="#9c9c9c", grid="#2a3038",
                  axis="#4a525c", ahead="#338ced", behind="#eb6263", peer="#858c94"),
}
FONT = "system-ui, -apple-system, 'Segoe UI', sans-serif"
WIDTH = 640  # Displayed at 380 to 800 px, so 15 units stay legible on a phone.


# Data ---------------------------------------------------------------------

def rows(path):
    path = EVIDENCE / path
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", newline="") as file:
        yield from csv.DictReader(file)


class Runs:
    """Samples by workload, block and build. Higher ratios favor `ours`."""

    def __init__(self, ours, peer, higher_is_better=False):
        self.ours, self.peer, self.rate = ours, peer, higher_is_better
        self.data = defaultdict(lambda: defaultdict(dict))

    def add(self, key, block, build, value):
        cell = self.data[key][block]
        if build in cell or not value > 0:
            raise ValueError(f"bad sample {key} {block} {build}")
        cell[build] = value

    def ratios(self, key):
        pairs = [(cell[self.ours], cell[self.peer]) for cell in self.data[key].values()]
        return [a / b if self.rate else b / a for a, b in pairs]

    def ratio(self, key):
        return median(self.ratios(key))

    def value(self, key, build):
        return median(cell[build] for cell in self.data[key].values())

    def all(self, operation=None):
        return [self.ratio(key) for key in self.data if operation in (None, key[1])]


def codec(path, block="block"):
    runs = Runs("pbrs", "prost")
    for row in rows(path):
        runs.add((row["case"], row["operation"]), row[block], row["backend"],
                 int(row["cpu_ns"]) / int(row["iterations"]))
    return runs


class BestRuns(Runs):
    """Compare each workload with the build that does best against `ours`."""

    def best(self, key):
        builds = [Runs(self.ours, peer) for peer in self.peer]
        for build in builds:
            build.data = self.data
        return min(builds, key=lambda build: build.ratio(key))

    def ratios(self, key):
        return self.best(key).ratios(key)

    def peer_value(self, key):
        return self.value(key, self.best(key).peer)


def kernel():
    runs = BestRuns("current", ("upb-fast", "upb-35", "upb-36", "upb-main"))
    for row in rows("kernel-peers-20261231/kernel.csv.gz"):
        runs.add((row["case"], row["operation"]), row["block"], row["role"],
                 int(row["cpu_ns"]) / (256 * int(row["batch"])))
    return runs


def grpc():
    """Both endpoints native against both endpoints Tonic, Prost on each."""
    runs = Runs("native", "tonic", higher_is_better=True)
    for row in rows("endpoints-20261231/samples.csv"):
        if row["pair"] in ("native", "tonic"):
            runs.add((row["shape"], int(row["stream_messages"])), row["repeat"], row["pair"],
                     float(row["rpc_s"]))
    return runs


class TonicRuns(Runs):
    """Calls per second and server CPU of each codec in the same Tonic server."""

    def __init__(self):
        super().__init__("fast", "prost", higher_is_better=True)
        self.cpu = Runs("fast", "prost")
        for path in sorted((EVIDENCE / "tonic-codec-20261231").glob("rpc-*.csv")):
            for row in rows(path):
                self.add(row["shape"], row["block"], row["codec"], float(row["rps"]))
                self.cpu.add(row["shape"], row["block"], row["codec"], float(row["server_us"]))

    def against(self, key, ours):
        return median(cell[ours] / cell["prost"] for cell in self.data[key].values())


def first_replies():
    runs = Runs("indexed", "tonic")
    with gzip.open(EVIDENCE / "slot-order-20261231/ahead.jsonl.gz", "rt") as file:
        for record in map(json.loads, file):
            for row in record["rows"]:
                runs.add(record["case"][0], record["block"], row["label"],
                         row["metrics"]["first_response_latency_nanos"]["p99_nanos"] / 1e6)
    return runs


NATIVE = codec("native-nested-20261231/samples.csv")
PACKED = codec("packed-windows-20261231/packed.csv", "pair")
SHUFFLED = codec("packed-windows-20261231/shuffled.csv", "pair")
KERNEL = kernel()
GRPC = grpc()
FIRST = first_replies()
TONIC = TonicRuns()

CODEC_WORK = [("parse_owned", "Parse"), ("read_all", "Parse and read"),
              ("round_trip", "Parse and serialize"), ("build", "Build and serialize")]
MESSAGES = [("rpc_sparse", "RPC message, one field set", NATIVE),
            ("rpc_mixed", "RPC message, all fields set", NATIVE),
            ("orders_128", "List of 128 RPC messages", NATIVE),
            ("chunks_64", "64 byte strings", NATIVE),
            ("packed_int32_256", "256 packed int32", PACKED)]
KERNEL_WORK = [
    ("Parse and read", [("parse", "Parse"), ("parse_scan", "Parse, read all"),
                        ("parse_read", "Parse, read one field"), ("parse_view", "Parse, compare views"),
                        ("parse_eq", "Parse, compare messages"), ("scan", "Read a parsed list")]),
    ("Change", [("parse_tree", "Parse, read via mut"), ("parse_edit", "Parse, edit a list"),
                ("edit", "Edit one field"), ("edit_child", "Edit a child"),
                ("edit_all", "Edit every part")]),
    ("Write", [("encode", "Serialize"), ("encode_tree", "Serialize after mut"),
               ("forward", "Parse and forward")]),
    ("Copy", [("clone", "Clone"), ("clone_scan", "Clone, read all"),
              ("clone_read", "Clone, read one field"), ("clone_view", "Clone, compare views"),
              ("clone_eq", "Clone, compare messages"), ("clone_tree", "Clone, read via mut")]),
]
RPC_WORK = [(("unary", 1), "Unary"), (("server_stream", 2), "2 replies"),
            (("server_stream", 4), "4 replies"), (("server_stream", 8), "8 replies"),
            (("server_stream", 128), "128 replies"), (("client_stream", 8), "8 uploads"),
            (("client_stream", 128), "128 uploads"), (("bidi", 8), "8 ping-pongs"),
            (("bidi_pipelined", 128), "128 pipelined")]
TONIC_WORK = [("tiny", "Tiny call: an ID and a name"), ("typical", "Typical order, nested fields"),
              ("list", "Reply with 100 records"), ("packed", "1,024 packed integers"),
              ("stream", "Stream of 128 small messages")]
TONIC_CODECS = [("fast", "Prost, fast codec"), ("pbrs", "pbrs messages")]
LEVEL = .015  # Medians closer to 1x than this are drawn as level.
RPC_KINDS = [("Unary", ["unary"]), ("Server streaming", ["server_stream"]),
             ("Client streaming", ["client_stream"]), ("Bidirectional", ["bidi", "bidi_pipelined"])]


def times(value):
    return f"{value:.2f}×" if value < 10 else f"{value:.1f}×"


def tally(values):
    return f"{sum(v > 1 for v in values)} of {len(values)}"


# Drawing ------------------------------------------------------------------

class Chart:
    def __init__(self, title, subtitle, alt):
        self.alt, self.parts, self.y = alt, [], 34
        self.text(20, self.y, title, size=21, weight=600)
        for line in subtitle:
            self.y += 22
            self.text(20, self.y, line, color="muted")
        self.y += 18

    def add(self, markup):
        self.parts.append(markup)

    def text(self, x, y, words, size=15, color="ink", anchor="start", weight=400):
        self.add(f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" fill="{{{color}}}" '
                 f'text-anchor="{anchor}" font-weight="{weight}">{escape(words)}</text>')

    def line(self, x1, y1, x2, y2, color="grid", width=1, dash=""):
        extra = f' stroke-dasharray="{dash}"' if dash else ""
        self.add(f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" '
                 f'stroke="{{{color}}}" stroke-width="{width}"{extra}/>')

    def bar(self, start, end, y, color, height=16):
        """A bar from its baseline, square there and rounded at the value."""
        side = 1 if end >= start else -1
        r = min(4, abs(end - start))
        self.add(f'<path d="M{start:.1f} {y:.1f}H{end - side * r:.1f}Q{end:.1f} {y:.1f} {end:.1f} {y + r:.1f}'
                 f'V{y + height - r:.1f}Q{end:.1f} {y + height:.1f} {end - side * r:.1f} {y + height:.1f}'
                 f'H{start:.1f}Z" fill="{{{color}}}"/>')

    def dot(self, x, y, color, r=4.0, opacity=1.0):
        fade = f' fill-opacity="{opacity}"' if opacity < 1 else ""
        self.add(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="{r}" fill="{{{color}}}"{fade} '
                 f'stroke="{{surface}}" stroke-width="1"/>')

    def notes(self, lines):
        self.y += 8
        for line in lines:
            self.y += 20
            self.text(20, self.y, line, size=14, color="muted")
        self.y += 18

    def svg(self, theme):
        body = "\n".join(self.parts)
        for name, value in THEMES[theme].items():
            body = body.replace("{" + name + "}", value)
        height = round(self.y)
        return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{height}" '
                f'viewBox="0 0 {WIDTH} {height}" role="img" aria-label="{escape(self.alt, {chr(34): "&quot;"})}" '
                f'font-family="{FONT}">\n<title>{escape(self.alt)}</title>\n'
                f'<rect width="{WIDTH}" height="{height}" rx="8" fill="{THEMES[theme]["surface"]}"/>\n'
                f'{body}\n</svg>\n')


class Axis:
    def __init__(self, left, right, low, high, log=True):
        self.f = math.log if log else float
        self.left, self.right, self.low, self.high = left, right, low, high

    def __call__(self, value):
        if not self.low <= value <= self.high:
            raise ValueError(f"{value} is off the axis")
        low, high = self.f(self.low), self.f(self.high)
        return self.left + (self.f(value) - low) / (high - low) * (self.right - self.left)

    def draw(self, chart, ticks, top, bottom, label="{:g}×"):
        for tick in ticks:
            chart.line(self(tick), top, self(tick), bottom)
            chart.text(self(tick), bottom + 18, label.format(tick), size=14, color="muted", anchor="middle")

    def reference(self, chart, top, bottom):
        chart.line(self(1), top, self(1), bottom, "muted", 1.5, "6 4")


def sides(chart, axis, peer):
    """Name both directions above the 1x line."""
    chart.y += 14
    x = axis(1)
    chart.text(x - 8, chart.y, f"← {peer} faster", size=14, color="muted", anchor="end")
    chart.text(x + 8, chart.y, "pbrs faster →", size=14, color="muted")
    chart.y += 10


def side(value):
    return "ahead" if value > 1 else "behind"


def headline():
    codec_rows = [(label, NATIVE.all(op)) for op, label in CODEC_WORK]
    rpc_rows = [(label, [GRPC.ratio(k) for k in GRPC.data if k[0] in kinds]) for label, kinds in RPC_KINDS]
    spoken = "; ".join(
        f"{peer}: " + ", ".join(f"{label.lower()} {times(median(v))}" for label, v in group)
        for peer, group in (("against Prost", codec_rows), ("against Tonic", rpc_rows)))
    chart = Chart("Typical speed against Prost and Tonic",
                  ["Median over all measured workloads of each kind. Longer is better."],
                  f"Bar chart of typical pbrs speed relative to its peers, where 1× is equal. {spoken}.")
    axis = Axis(196, 500, 0, 2.2, log=False)
    chart.y += 8
    for title, count, group in (("Messages: pbrs vs Prost", "Cases ahead", codec_rows),
                                ("gRPC: pbrs-grpc vs Tonic", "Workloads ahead", rpc_rows)):
        chart.y += 22
        chart.text(20, chart.y, title, size=16, weight=600)
        chart.text(620, chart.y, count, size=14, color="muted", anchor="end")
        chart.y += 12
        top = chart.y
        slot = len(chart.parts)
        for label, values in group:
            value = median(values)
            chart.text(186, chart.y + 19, label, anchor="end")
            chart.bar(axis(0), axis(value), chart.y + 5, side(value), 18)
            chart.text(axis(value) + 8, chart.y + 19, times(value), weight=600)
            chart.text(620, chart.y + 19, tally(values), color="muted", anchor="end")
            chart.y += 29
        under, chart.parts = chart.parts[slot:], chart.parts[:slot]
        chart.line(axis(0), top, axis(0), chart.y, "axis")
        chart.parts += under
        axis.reference(chart, top, chart.y)
        chart.text(axis(1), chart.y + 17, "1× = same speed", size=14, color="muted", anchor="middle")
        chart.y += 26
    chart.notes(["Messages: CPU time, 130 cases, December 31, 2026, Intel Xeon.",
                 "gRPC: calls per second, 9 workloads, both using Prost messages,",
                 "December 31, 2026, Intel Xeon. Shared virtual machines."])
    return chart


def protobuf_vs_prost():
    count = NATIVE.all()
    shown = [(label, [(name, runs.ratio((case, op))) for case, name, runs in MESSAGES if (case, op) in runs.data])
             for op, label in CODEC_WORK]
    chart = Chart("pbrs vs Prost: the same messages through each operation",
                  ["Relative speed by CPU time. Bars left of 1× are losses."],
                  "Bar chart of pbrs speed relative to Prost. " + " ".join(
                      f"{label}: " + ", ".join(f"{name} {times(v)}" for name, v in group) + "."
                      for label, group in shown))
    axis = Axis(270, 580, .5, 16)
    sides(chart, axis, "Prost")
    top = chart.y
    slot = len(chart.parts)
    for label, group in shown:
        chart.y += 24
        chart.text(20, chart.y, label, size=16, weight=600)
        chart.y += 8
        for name, value in group:
            x = axis(value)
            chart.text(218, chart.y + 16, name, anchor="end")
            chart.bar(axis(1), x, chart.y + 3, side(value))
            ahead = value > 1
            chart.text(x + (7 if ahead else -7), chart.y + 16, times(value), anchor="start" if ahead else "end")
            chart.y += 24
    chart.y += 8
    marks, chart.parts = chart.parts[slot:], chart.parts[:slot]
    axis.draw(chart, [.5, 1, 2, 4, 8, 16], top, chart.y)
    chart.parts += marks
    axis.reference(chart, top, chart.y)
    chart.y += 22
    chart.notes(["Log scale. Medians of eight paired blocks, December 31, 2026, Intel Xeon.",
                 "Five inputs of different shapes. The win map chart shows"
                 f" all {len(count)} cases."])
    return chart


def strips(chart, axis, ticks, groups, runs, peer, label_right, pitch, size=3.5, extremes=()):
    """One row of dots per operation, one dot per case."""
    sides(chart, axis, peer)
    top, gap = chart.y, 2 * size
    slot = len(chart.parts)
    for title, work in groups:
        if title:
            chart.y += 24
            chart.text(20, chart.y, title, size=16, weight=600)
            chart.y += 4
        for op, label in work:
            middle = chart.y + pitch / 2
            values = sorted((runs.ratio(key), key[0]) for key in runs.data if key[1] == op)
            chart.text(label_right, middle + 5, label, anchor="end")
            chart.text(624, middle + 5, tally([v for v, _ in values]), size=14, color="muted", anchor="end")
            placed = []
            for value, case in values:
                x = axis(value)
                # Stack dots that would overlap, alternating above and below.
                for step in range(40):
                    y = middle + (step + 1) // 2 * (gap if step % 2 else -gap)
                    if abs(y - middle) > pitch / 2 - size + .5:
                        y = middle
                        break
                    if all((x - a) ** 2 + (y - b) ** 2 >= gap ** 2 for a, b in placed):
                        break
                placed.append((x, y))
                chart.dot(x, y, side(value), size + .5)
                if (case, op) in extremes:
                    chart.text(*extremes[case, op](x, y), f"{times(value)}", size=14, color="ink", anchor="middle")
            x = axis(median(v for v, _ in values))
            chart.line(x, middle - pitch / 2 + 3, x, middle + pitch / 2 - 3, "ink", 2)
            chart.y += pitch
    chart.y += 6
    marks, chart.parts = chart.parts[slot:], chart.parts[:slot]
    axis.draw(chart, ticks, top, chart.y)
    axis.reference(chart, top, chart.y)
    chart.parts += marks
    chart.y += 22


def win_map():
    values = NATIVE.all()
    chart = Chart(f"Every message case against Prost: {tally(values)} ahead",
                  ["One dot per case. Upright bars mark medians. Right: cases ahead."],
                  f"Dot plot of all {len(values)} message cases against Prost on a log scale. " + " ".join(
                      f"{label}: ahead in {tally(NATIVE.all(op))}, median {times(median(NATIVE.all(op)))}."
                      for op, label in CODEC_WORK))
    low, high = min(values), max(values)
    named = {key: (lambda x, y: (x, y - 10)) for key in NATIVE.data if NATIVE.ratio(key) in (low, high)}
    strips(chart, Axis(190, 545, .25, 64), [.25, 1, 4, 16, 64], [("", CODEC_WORK)], NATIVE, "Prost", 166, 78, extremes=named)
    others = PACKED.all() + SHUFFLED.all()
    chart.notes(["Log scale. Medians of eight paired blocks, December 31, 2026, Intel Xeon.",
                 f"A separate run led Prost in {tally(others)} packed integer cases."])
    return chart


def kernel_vs_upb():
    values = KERNEL.all()
    chart = Chart(f"Google kernel vs C upb: {tally(values)} cases ahead",
                  ["One dot per case. Upright bars mark medians. Right: cases ahead."],
                  f"Dot plot of {len(values)} cases against the best of four C upb builds on a log scale. " + " ".join(
                      f"{label}: ahead in {tally(KERNEL.all(op))}." for _, work in KERNEL_WORK for op, label in work))
    strips(chart, Axis(236, 545, .125, 400), [.25, 1, 4, 16, 64, 256], KERNEL_WORK, KERNEL, "C upb", 212, 31, 3)
    chart.notes(["Log scale. Best of C upb 35.1 (gcc and clang), 36.2 and main. Medians of 14 blocks,",
                 "December 31, 2026, x86-64. Clones share data in pbrs and copy it in C upb."])
    return chart


def grpc_vs_tonic():
    chart = Chart("pbrs-grpc vs Tonic: calls per second",
                  ["Client and server from one stack, Prost messages on both sides.",
                   "Large dot: median. Small dots: each of six paired blocks."],
                  "Dot plot of pbrs-grpc throughput relative to Tonic, median of six blocks. " + ", ".join(
                      f"{label} {times(GRPC.ratio(key))}" for key, label in RPC_WORK) + ".")
    spread = [r for key, _ in RPC_WORK for r in GRPC.ratios(key)]
    axis = Axis(158, 520, min(.75, min(spread)), max(2, max(spread)))
    chart.y += 4
    sides(chart, axis, "Tonic")
    top = chart.y
    slot = len(chart.parts)
    for key, label in RPC_WORK:
        middle = chart.y + 17
        values, value = GRPC.ratios(key), GRPC.ratio(key)
        chart.text(140, middle + 5, label, anchor="end")
        chart.line(axis(min(values)), middle, axis(max(values)), middle, "axis", 2)
        for each in values:
            chart.dot(axis(each), middle, side(each), 4, .55)
        chart.dot(axis(value), middle, side(value), 8)
        chart.text(620, middle + 5, times(value), anchor="end", weight=600)
        chart.y += 34
    marks, chart.parts = chart.parts[slot:], chart.parts[:slot]
    ticks = [t for t in (.5, .75, 1, 1.5, 2, 3) if axis.low <= t <= axis.high]
    axis.draw(chart, ticks, top, chart.y)
    axis.reference(chart, top, chart.y)
    chart.parts += marks
    chart.y += 22
    chart.notes(["Log scale. One connection, 8 calls in flight, 1 KiB per message, two CPUs",
                 "per endpoint. December 31, 2026, shared Intel Xeon."])
    return chart


def level(value):
    return abs(value - 1) < LEVEL


def tonic_codecs():
    ratios = {(key, codec): TONIC.against(key, codec) for key, _ in TONIC_WORK for codec in ("fast", "pbrs", "raw")}
    blocks = min(len(TONIC.data[key]) for key, _ in TONIC_WORK)
    chart = Chart("Inside one Tonic server: calls per second against Prost",
                  ["Only the messages and their codec change. Longer is better, gray is level."],
                  "Bar chart of calls per second relative to Tonic with its Prost codec. " + " ".join(
                      f"{label}: " + ", ".join(f"{name} {times(ratios[key, codec])}" for codec, name in TONIC_CODECS)
                      + f", limit {times(ratios[key, 'raw'])}." for key, label in TONIC_WORK))
    axis = Axis(236, 574, min(.9, .97 * min(ratios.values())), max(4, 1.03 * max(ratios.values())))
    chart.y += 14
    chart.text(axis(1) + 8, chart.y, "faster than Prost →", size=14, color="muted")
    chart.y += 10
    top = chart.y
    slot = len(chart.parts)
    for key, label in TONIC_WORK:
        chart.y += 24
        chart.text(20, chart.y, label, size=16, weight=600)
        chart.y += 8
        for codec, name in (*TONIC_CODECS, ("raw", "ready-made bytes")):
            value = ratios[key, codec]
            color = "axis" if codec == "raw" else "peer" if level(value) else side(value)
            chart.text(226, chart.y + 16, name, anchor="end", color="muted" if codec == "raw" else "ink")
            chart.bar(axis(1), axis(value), chart.y + 3, color)
            chart.text(max(axis(value), axis(1)) + 7, chart.y + 16, times(value),
                       color="muted" if codec == "raw" else "ink")
            chart.y += 24
    chart.y += 8
    marks, chart.parts = chart.parts[slot:], chart.parts[:slot]
    axis.draw(chart, [t for t in (1, 1.5, 2, 3, 4) if t <= axis.high], top, chart.y)
    chart.parts += marks
    axis.reference(chart, top, chart.y)
    chart.y += 22
    chart.notes(["Ready-made bytes: no codec work at all, so the most that a codec can reach.",
                 f"Log scale. Medians of {blocks} paired blocks, Tonic 0.14.11 on both ends, one busy",
                 "server CPU, 256 calls in flight. December 31, 2026, shared Intel Xeon."])
    return chart


LOADS = [("below", "128 calls"), ("double", "512 calls"), ("quad", "1,024 calls"), ("no-gap", "512, no pause")]


def first_reply():
    spoken = "; ".join(f"{label}: pbrs {FIRST.value(key, 'indexed'):.1f} ms, Tonic {FIRST.value(key, 'tonic'):.1f} ms"
                       for key, label in LOADS)
    chart = Chart("Slowest 1% of first replies: pbrs client vs Tonic client",
                  ["p99 wait for the first reply, in milliseconds. Shorter is better."],
                  f"Bar chart of first-reply p99 against one fixed Tonic server. {spoken}.")
    axis = Axis(158, 560, 0, 50, log=False)
    chart.y += 16
    for x, color, name in ((158, "ahead", "pbrs-grpc client"), (308, "peer", "Tonic client")):
        chart.add(f'<rect x="{x}" y="{chart.y - 11}" width="12" height="12" rx="2" fill="{{{color}}}"/>')
        chart.text(x + 18, chart.y, name, color="muted")
    chart.y += 14
    top = chart.y
    slot = len(chart.parts)
    for key, label in LOADS:
        chart.text(140, chart.y + 30, label, anchor="end")
        for offset, build, color in ((7, "indexed", "ahead"), (25, "tonic", "peer")):
            value = FIRST.value(key, build)
            chart.bar(axis(0), axis(value), chart.y + offset, color)
            chart.text(axis(value) + 7, chart.y + offset + 13, f"{value:.1f}")
        chart.y += 50
    marks, chart.parts = chart.parts[slot:], chart.parts[:slot]
    axis.draw(chart, [0, 10, 20, 30, 40, 50], top, chart.y, "{:g}")
    chart.parts += marks
    chart.y += 22
    chart.notes(["Calls in flight on one connection to the same Tonic server, which allows 256",
                 "streams. Medians of six runs, December 31, 2026, shared Intel Xeon. New calls",
                 "wait for old ones, so this is not latency at a fixed request rate."])
    return chart


CHARTS = {"headline": headline, "protobuf-vs-prost": protobuf_vs_prost, "protobuf-win-map": win_map,
          "kernel-vs-upb": kernel_vs_upb, "grpc-vs-tonic": grpc_vs_tonic, "grpc-first-reply": first_reply,
          "tonic-codecs": tonic_codecs}


# Tables -------------------------------------------------------------------

def table(headers, body):
    lines = ["| " + " | ".join(headers) + " |", "| --- |" + " ---: |" * (len(headers) - 1)]
    return "\n".join(lines + ["| " + " | ".join(row) + " |" for row in body])


def ns(value):
    return f"{value:,.1f}" if value < 1000 else f"{value:,.0f}"


def protobuf_table():
    picks = [("rpc_sparse", "read_all", "One-field RPC message, parse and read", NATIVE),
             ("rpc_mixed", "read_all", "Full RPC message, parse and read", NATIVE),
             ("rpc_mixed", "round_trip", "Full RPC message, parse and serialize", NATIVE),
             ("orders_128", "read_all", "128 RPC messages, parse and read", NATIVE),
             ("packed_int32_256", "read_all", "256 packed `int32`, parse and read", PACKED),
             ("orders_128", "build", "128 RPC messages, build and serialize", NATIVE),
             ("rpc_mixed", "build", "Full RPC message, build and serialize", NATIVE),
             ("rpc_sparse", "build", "One-field RPC message, build and serialize", NATIVE)]
    return table(["CPU ns per message", "pbrs", "Prost", "pbrs speed"],
                 [[label, ns(runs.value((case, op), "pbrs")), ns(runs.value((case, op), "prost")),
                   times(runs.ratio((case, op)))] for case, op, label, runs in picks])


def kernel_table():
    picks = [("gm2_typical", "forward", "GoogleMessage2, parse and forward"),
             ("gm2_typical", "edit", "GoogleMessage2, edit one field"),
             ("gm1_proto3_typical", "edit_all", "GoogleMessage1, edit every part"),
             ("gm2_typical", "edit_all", "GoogleMessage2, edit every part"),
             ("request_typical", "edit", "gRPC request, edit one field"),
             ("response_typical", "edit_child", "gRPC response, edit a child"),
             ("request_tiny", "edit_all", "4-byte gRPC request, edit every part")]
    return table(["CPU ns per operation", "pbrs kernel", "C upb", "pbrs speed"],
                 [[label, ns(KERNEL.value((case, op), "current")), ns(KERNEL.peer_value((case, op))),
                   times(KERNEL.ratio((case, op)))] for case, op, label in picks])


def grpc_table():
    return table(["Calls per second", "pbrs-grpc", "Tonic", "pbrs-grpc speed"],
                 [[label, f"{GRPC.value(key, 'native'):,.0f}", f"{GRPC.value(key, 'tonic'):,.0f}",
                   f"{times(GRPC.ratio(key))}"] for key, label in RPC_WORK])


def tonic_table():
    def cell(key, codec):
        return f"{TONIC.value(key, codec):,.0f} ({times(TONIC.against(key, codec))})"

    return table(["Calls per second", "Prost", "Prost, fast codec", "pbrs messages", "Server CPU µs per call"],
                 [[label, f"{TONIC.value(key, 'prost'):,.0f}", cell(key, "fast"), cell(key, "pbrs"),
                   " / ".join(f"{TONIC.cpu.value(key, codec):.1f}" for codec in ("prost", "fast", "pbrs"))]
                  for key, label in TONIC_WORK])


def tonic_summary():
    """The claims that prose makes about the study, so that they fail with it."""
    tiny = [TONIC.against("tiny", codec) for codec, _ in TONIC_CODECS]
    fast, pbrs = (TONIC.against("list", codec) for codec, _ in TONIC_CODECS)
    if not (all(abs(ratio - 1) < 2 * LEVEL for ratio in tiny) and pbrs > fast > 1 + LEVEL):
        raise ValueError("the Tonic study no longer supports the summary, so rewrite it")
    return ("Replies with 100 records ran at"
            f" {times(fast)} the speed of Tonic's own Prost codec when only\n"
            f"the codec changed, and at {times(pbrs)} with pbrs messages. Tiny calls were level,\n"
            "because the transport does nearly all of their work.")


def losses_table():
    names = dict(CODEC_WORK)
    behind = sorted((NATIVE.ratio(key), key) for key in NATIVE.data if NATIVE.ratio(key) <= 1)
    return table(["CPU ns per message", "pbrs", "Prost", "vs Prost"],
                 [[f"`{key[0]}`, {names[key[1]].lower()}", ns(NATIVE.value(key, "pbrs")),
                   ns(NATIVE.value(key, "prost")), times(value)] for value, key in behind])


TABLES = {"README.md": {"protobuf": protobuf_table, "kernel": kernel_table, "grpc": grpc_table,
                        "tonic": tonic_table},
          "protobuf.md": {"losses": losses_table},
          "../guides/tonic.md": {"tonic-summary": tonic_summary},
          "../../README.md": {"tonic-summary": tonic_summary}}


def filled(page, tables):
    for name, make in tables.items():
        start, end = f"<!-- charts.py {name} -->", "<!-- end -->"
        page, found = re.subn(re.escape(start) + r".*?" + re.escape(end),
                              lambda _: f"{start}\n{make()}\n{end}", page, flags=re.S)
        if found != 1:
            raise ValueError(f"expected one {start} block")
    return page


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="compare committed files with the data")
    args = parser.parse_args()
    wanted = {}
    for name, draw in CHARTS.items():
        chart = draw()
        for theme in THEMES:
            wanted[OUT / f"{name}{theme}.svg"] = chart.svg(theme)
    for name, tables in TABLES.items():
        wanted[HERE / name] = filled((HERE / name).read_text(encoding="utf-8"), tables)
    if args.check:
        stale = [p for p, text in wanted.items() if not p.is_file() or p.read_text(encoding="utf-8") != text]
        stale += sorted(set(OUT.glob("*.svg")) - set(wanted))
        for path in stale:
            print(f"{path.relative_to(HERE)} does not match the raw samples", file=sys.stderr)
        if stale:
            sys.exit("Run python3 docs/benchmarks/charts.py")
        print(f"{len(wanted)} files match the raw samples")
        return
    OUT.mkdir(exist_ok=True)
    for path, text in wanted.items():
        path.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    main()
