"""Join one fresh native-client connection to its server. Never pool launch IDs."""
from collections import defaultdict
from pathlib import Path
import struct
import sys
from runpy import run_path
from unittest.mock import patch


def previous(letter):
    # The two evidence packets both name their driver "capture".
    folder = Path("docs/evidence") / ("rx-10" + letter)
    original = sys.path[:]
    try:
        with patch.dict(sys.modules):
            for key in ("capture", "compare", "prepare"):
                sys.modules.pop(key, None)
            sys.path.insert(0, str(folder))
            report = run_path(str(folder / "report.py"))
            return report, sys.modules["capture"]
    finally:
        sys.path[:] = original


K, wire = previous("k")
L, wake = previous("l")
wire.MARKS = wake.STREAM
require = wire.require
CLIENT = struct.Struct("<4Q")
MESSAGE = 5 + 3 + 3 + 1024  # gRPC, nested field/length, bytes field/length, body


def read(trace, budget_bytes, stages_bytes, client_bytes, count):
    """Use RX-10k's socket trace format, server stages and the client snapshot."""
    trace.seek(0)
    size, = struct.unpack("<Q", trace.read(8))
    trace.seek(0)
    require(size >= wire.HEADER.size, "missing socket")
    body = trace.read(size)
    raw = wire.unpack(body, budget_bytes, stages_bytes)
    raw["accepts"] = wire.HEADER.unpack_from(body)[2]
    raw["clients"] = list(CLIENT.iter_unpack(client_bytes))
    require(len(raw["clients"]) == len(raw["streams"]) == count, "missing streams")
    return raw


def boundaries(raw, count):
    """Call indexes of HEADERS, first DATA payload and completed first-reply frame."""
    frames = raw["frames"]
    spans = K["partition"](raw["calls"], frames, raw["bytes"])
    first, last, payload = {}, {}, {}
    for i, call in enumerate(spans):
        for j, off, n in call:
            first.setdefault(j, i)
            last[j] = i
            if off + n > 9:
                payload.setdefault(j, i)
    by_id = defaultdict(list)
    for i, frame in enumerate(frames):
        sid, length, kind, flags = frame
        require(all(type(v) is int and v >= 0 for v in frame), "frame fields")
        if sid == 0 or (kind, flags, length) == (8, 0, 4):
            continue
        require(0 < sid < count * 2 and sid % 2 == 1, "wire stream ID")
        by_id[sid].append(i)
    require(set(by_id) == set(range(1, count * 2, 2)), "missing response")
    result = {}
    for sid, indexes in by_id.items():
        require(len(indexes) >= 3, "missing frames")
        h, *body, t = indexes
        require(tuple(frames[h][2:]) == (1, 4) and tuple(frames[t][2:]) == (1, 5), "response headers")
        start = complete = None
        size = 0
        for i in body:
            require(tuple(frames[i][2:]) == (0, 0), "expected unpadded DATA")
            if frames[i][1] and start is None:
                start = payload[i]
            size += frames[i][1]
            if size >= MESSAGE and complete is None:
                complete = last[i]
        require(size == MESSAGE * 4 and last[h] <= start <= complete <= last[t], "incomplete replies")
        result[sid] = (first[h], last[h], start, complete, last[t])
    return result


def join(raw, peer, count):
    """One dict per odd stream ID. Times are absolute CLOCK_MONOTONIC_RAW ns."""
    require(peer in ("native", "tonic") and count > 0 and raw["accepts"] == 1, "connection")
    require(len(raw["clients"]) == len(raw["streams"]) == count, "row count")
    wire_ids = boundaries(raw, count)
    if peer == "native":
        # Preserve the original exact wake/queue attribution checks at pilot sizes too.
        with patch.dict(L["analyze"].__globals__, COUNT=count), \
             patch.dict(wake.totals.__globals__, COUNT=count):
            L["analyze"](raw)
    else:
        require(not raw["polls"] and not raw["grants"] and not any(raw["wakes"]), "native owner on Tonic")
    out = []
    previous_queue = 0
    for i, (client, s) in enumerate(zip(raw["clients"], raw["streams"], strict=True)):
        sid, start, decoded, done = client
        require(sid == i * 2 + 1 and len(s) == 35 and
                all(type(v) is int and v >= 0 for v in (*s, *client)), "ID or field")
        h0, h1, d0, d1, t1 = (raw["calls"][index] for index in wire_ids[sid])
        queued, data, popped, admitted, first, submitted, encoded, polls, active = s[:9]
        handler, spawn, spawned, producer = s[10:14]
        require(previous_queue <= queued and 0 < start <= queued <= popped <= admitted <= first
                <= handler <= spawn <= spawned <= submitted <= encoded <= h0[0], "queue and header order")
        require(queued <= data <= handler and spawn <= producer <= d0[0] and polls > 0
                and 0 < active <= submitted - first, "request or service order")
        # A client can consume bytes before the sending thread timestamps
        # syscall return. Require the call START, not its END, before decode.
        require(d1[0] <= decoded <= done and t1[0] <= done, "reply or trailer after client")
        previous_queue = queued
        if peer == "tonic":
            require(not any(s[14:]), "unexpected native probe on Tonic")
        out.append(dict(sid=sid, start=start, queued=queued, popped=popped,
                        admitted=admitted, first=first, handler=handler, submitted=submitted,
                        encoded=encoded, header_start=h0[0], header_end=h1[1],
                        data_start=d0[0], data_end=d0[1], frame_start=d1[0], frame_end=d1[1],
                        decoded=decoded, done=done, deferred=bool(s[15]) if peer == "native" else None,
                        deferred_end=s[32], dispatched=s[22], resumed=s[33]))
    return out
