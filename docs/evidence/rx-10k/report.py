"""Replay RX-10k from the repo root. No network, builds or live traffic."""
from bisect import bisect_left, bisect_right
from collections import Counter, defaultdict
import errno
import json
import lzma
from math import ceil
from pathlib import Path
from re import fullmatch
import sys

from capture import CASES, COMMANDS, COUNT, J, compare, jobs, require


def natural(value):
    return type(value) is int and value >= 0


def partition(calls, frames, total):
    """Per syscall, return (frame index, offset in frame, accepted bytes).

    The observer appends a frame only when its final byte arrives. Walk all
    bytes in order, including the 9-byte headers and control frames. A short
    call can finish zero frames, and an error advances neither cursor.
    """
    require(natural(total), "byte count")
    out = []
    offset = frame = used = last = 0
    for row in calls:
        start, end, at, requested, result, tid, err, method, completed = row
        require(all(type(v) is int for v in row) and 0 < start <= end and last <= start
                and at == offset and requested >= 0 and -1 <= result <= requested
                and tid > 0 and err >= 0 and (result < 0) == (err > 0)
                and 1 <= method <= 5, "socket call")
        last = end
        left = max(result, 0)
        offset += left
        parts = []
        first = frame
        while left:
            require(frame < len(frames), "bytes past last frame")
            length = frames[frame][1]
            require(type(length) is int and 0 <= length < 1 << 24, "frame length")
            size = 9 + length
            n = min(left, size - used)
            parts.append((frame, used, n))
            used += n
            left -= n
            if used == size:
                frame += 1
                used = 0
        require(completed == frame - first, "wrong completion boundary")
        out.append(parts)
    require(offset == total and frame == len(frames) and not used, "incomplete byte coverage")
    return out


def budget(raw):
    polls = raw["polls"]
    counts = J["totals"](dict(wakes=raw["wakes"], polls=[p[:14] for p in polls]))
    require(not counts["other"], "unattributed budget")
    last = 0
    for p in polls:
        begin, end, tid = p[14:]
        require(all(map(natural, p[14:])), "outer poll fields")
        require(0 < begin <= end and last <= begin and tid > 0, "outer poll order")
        last = end
    # One connection. Match by order, then independently check timestamps
    # and Linux thread IDs. Never match by nearest timestamp.
    owners = (p for p in polls for _ in range(p[3]))
    last = 0
    for grant, call, p in zip(raw["grants"], raw["calls"], owners, strict=True):
        require(natural(grant) and last <= grant and p[14] <= grant <= call[0] <= call[1] <= p[15]
                and p[16] == call[5], "grant and socket call disagree")
        last = call[1]
    return counts


def writes(raw, counts):
    calls, frames = raw["calls"], raw["frames"]
    spans = partition(calls, frames, raw["bytes"])
    # A write shared by streams has one classification, even if it contains
    # multiple frames of the same kind. Keep separate per-RPC boundaries.
    first, last = {}, {}
    labels = {(1, 4): "H", (0, 0): "D", (1, 5): "T"}
    controls = Counter()
    responses = defaultdict(list)
    for i, (sid, length, kind, flags) in enumerate(frames):
        require(all(map(natural, frames[i])), "frame fields")
        if not sid:
            controls[kind, flags, length] += 1
        else:
            require((kind, flags) in labels, "unexpected stream frame")
            responses[sid].append(i)
    expected = Counter({(4, 0, 30): 1, (4, 1, 0): 1, (8, 0, 4): 1})
    # A connection may send GOAWAY after the last response, before snapshot.
    if tuple(frames[-1]) == (0, 8, 7, 0):
        expected[7, 0, 8] += 1
        counts["terminal_goaway"] += 1
    require(controls == expected, "unexpected connection control frames")
    require(set(responses) == set(range(1, 2 * COUNT, 2)), "stream IDs")
    counts.update(bytes=raw["bytes"], frames=len(frames), controls=sum(controls.values()),
                  no_bytes=0, would_block=0, zero_result=0, other_error=0)
    for i, (c, parts) in enumerate(zip(calls, spans, strict=True)):
        counts[("write_fn", "writev", "send", "sendmsg", "sendto")[c[7] - 1]] += 1
        if not parts:
            counts["no_bytes"] += 1
            if c[4] == 0:
                counts["zero_result"] += 1
            elif c[6] in (errno.EAGAIN, errno.EWOULDBLOCK):
                counts["would_block"] += 1
            else:
                counts["other_error"] += 1
            continue
        counts["partial_write"] += c[4] < c[3]
        types, streams = set(), set()
        for j, _, _ in parts:
            sid, _, kind, flags = frames[j]
            first.setdefault(j, i)
            last[j] = i
            types.add(labels[kind, flags] if sid else "C")
            if sid:
                streams.add(sid)
        counts["shared"] += len(streams) > 1
        counts["shape_" + "".join(sorted(types))] += 1
        counts["continuation"] += parts[0][1] > 0
        counts["payload_continuation"] += parts[0][1] >= 9
    prior = defaultdict(set)
    boundaries = {}
    for sid, indexes in responses.items():
        require(len(indexes) >= 3, "missing response frames")
        h, *data, t = indexes
        require(tuple(frames[h][2:]) == (1, 4) and tuple(frames[t][2:]) == (1, 5)
                and all(tuple(frames[i][2:]) == (0, 0) for i in data)
                and sum(frames[i][1] for i in data) == 4140, "headers, DATA or trailers")
        start_split = last[h] != first[data[0]]
        end_split = last[data[-1]] != first[t]
        counts["head_joined"] += not start_split
        counts["tail_joined"] += not end_split
        counts["head_split"] += start_split
        counts["tail_split"] += end_split
        counts["both_split"] += start_split and end_split
        counts["data_frames"] += len(data)
        counts["one_4140"] += len(data) == 1
        # Only expose a trailer's split once its write has finished. Multiple
        # trailers can finish together. Avoid picking a winner by stream ID.
        prior[calls[last[t]][1]].add(end_split)
        boundaries[sid] = (calls[first[h]][0], calls[first[data[0]]][0])
    return prior, boundaries


def analyze(raw):
    """Return poll and wire counters, and one interval record per RPC in ns."""
    counts = budget(raw)
    prior, boundaries = writes(raw, counts)
    times = sorted(prior)
    polls = raw["polls"]
    begins = [p[14] for p in polls]
    gates, empty = Counter(), Counter()
    samples = []
    require(len(raw["streams"]) == COUNT, "stream count")
    previous_queue = previous_pop = 0
    for sid, s in zip(range(1, 2 * COUNT, 2), raw["streams"], strict=True):
        require(all(map(natural, s)), "stream fields")
        (queued, data, popped, dispatch, first, submitted, encoded, n, active, cpu,
         handler, spawn, spawned, producer, gate, exhausted, accept, returned) = s
        head_write, data_write = boundaries[sid]
        require(previous_queue <= queued and previous_pop <= popped, "accept queue order")
        previous_queue, previous_pop = queued, popped
        require(0 < queued <= popped <= dispatch <= first <= gate <= handler <= spawn
                <= spawned <= submitted <= encoded <= head_write
                and queued <= data <= gate and spawn <= producer <= data_write
                and 0 < accept <= returned <= popped and queued <= returned
                and n > 0 and active <= submitted - first,
                "stream stage order")
        require(not exhausted or gate <= exhausted <= handler, "budget marker order")
        i = bisect_right(begins, gate) - 1
        require(i >= 0 and max(gate, exhausted) <= polls[i][15], "handler outside outer poll")
        a = bisect_right(begins, accept) - 1
        require(a >= 0 and dispatch <= polls[a][15], "accept outside outer poll")
        gates[i] += 1
        empty[i] += bool(exhausted)
        # A depleted handler can resume in a later outer poll. Separate
        # the first inter-poll gap from work inside the connection task.
        resumed = bisect_right(begins, handler) - 1
        require(i <= resumed and handler <= polls[resumed][15], "handler resumption")
        idle = begins[i + 1] - polls[i][15] if resumed > i else 0
        if exhausted:
            # Count each delayed handler at most once even if multiple
            # intervening connection polls handle other requests.
            middle = polls[i + 1:resumed]
            counts["two_polls"] += n == 2
            counts["intervening"] += bool(middle)
            counts["intervening_budget"] += any(p[1] for p in middle)
            counts["intervening_handler"] += any(p[11] > p[12] for p in middle)
        j = bisect_left(times, queued)
        label = "none"
        if j:
            kinds = prior[times[j - 1]]
            label = "mixed" if len(kinds) > 1 else ("split" if True in kinds else "joined")
        # poll_closed can itself enqueue this request. Only count the overlap
        # with queue residency, not time spent before the request was queued.
        samples.append(dict(prior=label, pending=popped - queued,
                            before=max(accept - queued, 0), drive=returned - max(accept, queued),
                            handoff=popped - returned, headers=submitted - first,
                            gap=submitted - first - active, empty=bool(exhausted),
                            late=data > first, repoll=n > 1, crossed=resumed > i,
                            skipped=resumed - i, idle=idle, start_delay=handler - gate))
    for i, p in enumerate(polls):
        require((gates[i], empty[i]) == (p[11], p[12]), "per-poll handler counts")
    return counts, samples


def p99(rows, key):
    """Pooled nearest rank in microseconds. Small groups may yield a maximum."""
    return sorted(r[key] for r in rows)[ceil(.99 * len(rows)) - 1] / 1000


def report(path):
    with lzma.open(path, "rt") as source:
        data = json.load(source)
    require(data["commands"] == COMMANDS and data["workers"] == 2
            and len(data["hashes"]) == len(set(data["hashes"])) == 3
            and all(fullmatch("[0-9a-f]{64}", h) for h in data["hashes"]), "capture configuration")
    print("CPUs", data["cpus"], "throttles", data["end"]["nr_throttled"] - data["start"]["nr_throttled"])
    totals, samples = defaultdict(Counter), defaultdict(list)
    for row, job in zip(data["rows"], jobs(), strict=True):
        compare.check(row, job)
        c, s = analyze(row["raw"])
        totals[job[1]].update(c)
        samples[job[1]].extend(s)
    for case in CASES:
        print(case, json.dumps(dict(sorted(totals[case].items()))))
    print("Pooled nearest-rank p99 in µs. Each column can select a different RPC.")
    print("Group by the last trailer write completed before enqueue. Split means a separate final DATA write.")
    print("Groups can be small and share a preceding write. The comparison is descriptive.")
    print("| Slots | Previous trailers | RPCs | Pending | Before accept | In poll_closed | First poll to headers | No budget |")
    print("|---|---|---:|---:|---:|---:|---:|---:|")
    for case in CASES:
        for label in ("all", "split", "joined", "mixed", "none"):
            rows = [r for r in samples[case] if label == "all" or r["prior"] == label]
            if rows:
                values = [f"{p99(rows, k):.2f}" for k in ("pending", "before", "drive", "headers")]
                print("|", case[5:], "|", label, "|", len(rows), "|", " | ".join(values),
                      "|", sum(r["empty"] for r in rows), "|")
    for case in CASES:
        for empty in (True, False):
            rows = [r for r in samples[case] if r["empty"] == empty]
            if rows:
                print(case, "empty" if empty else "budget", len(rows),
                      "later outer poll", sum(r["crossed"] for r in rows),
                      "late DATA", sum(r["late"] for r in rows),
                      "repolls", sum(r["repoll"] for r in rows),
                      "headers p99 µs", round(p99(rows, "headers"), 2),
                      "between polls p99 µs", round(p99(rows, "gap"), 2))
                if empty:
                    print(case, "polls until resumption", dict(Counter(r["skipped"] for r in rows)),
                          "p99 µs to handler", round(p99(rows, "start_delay"), 2),
                          "first outer poll gap", round(p99(rows, "idle"), 2),
                          "gap at least half of delay",
                          sum(2 * r["idle"] >= r["start_delay"] for r in rows))


if __name__ == "__main__":
    report(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).with_name("writes.json.xz"))
