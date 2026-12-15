"""Drive a bounded retry outage on loopback and replay the recorded call ledger."""
from concurrent.futures import ThreadPoolExecutor
import gzip
import json
from pathlib import Path
import select
import socket
from statistics import median
import subprocess
import sys
import threading
import time

HERE = Path(__file__).resolve().parent
WIDTH, WAVES = 8, 4
DOWN = WIDTH * WAVES
HALF, LAST = 40, 44
CLIENTS = ("native", "grpc-go", "grpcio")
READBACK = HERE / "outage.json.gz"
PREFACE = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"


def request(i):
    return b"\x0a\x02" + f"{i:02}".encode()


def frames(data):
    """Count complete frames through the last response, excluding an optional teardown fragment."""
    pos = body = 0
    streams, closed = set(), set()
    while pos + 9 <= len(data):
        size = int.from_bytes(data[pos:pos + 3], "big")
        if pos + 9 + size > len(data):
            break
        kind, flags = data[pos + 3:pos + 5]
        stream = int.from_bytes(data[pos + 5:pos + 9], "big")
        if kind == 1:
            assert flags & 4, "the small headers must fit one frame"
            streams.add(stream)
        if kind in (0, 1) and flags & 1:
            assert stream not in closed
            closed.add(stream)
        if kind == 0:
            assert not flags & 8, "unexpected DATA padding"
            body += size
        pos += 9 + size
    assert closed == streams
    return streams, body


def forward(listener, target, stop):
    """Pass one plaintext connection through unchanged. Count both HTTP/2 byte streams."""
    sent, received = bytearray(), bytearray()
    with listener.accept()[0] as client, socket.create_connection(target, timeout=5) as server:
        for sock in (client, server):
            sock.settimeout(5)
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        while not stop.is_set():
            ready, _, _ = select.select([listener, client, server], [], [], 0.05)
            assert listener not in ready, "unexpected second connection"
            for src in ready:
                dst, data = (server, sent) if src is client else (client, received)
                try:
                    chunk = src.recv(65536)
                    if not chunk:
                        stop.set()
                        break
                    dst.sendall(chunk)
                    data.extend(chunk)
                except (ConnectionResetError, BrokenPipeError):
                    # A client may reset at teardown. Require every handler's
                    # END_STREAM in both directions and every caller result.
                    stop.set()
                    break
    assert sent.startswith(PREFACE)
    streams, upload = frames(sent[len(PREFACE):])
    responses, download = frames(received)
    assert streams == responses
    return dict(request_bytes=len(sent), response_bytes=len(received),
                requests=len(streams), request_data=upload, response_data=download)


def grpcio_client(address, policy):
    import grpc

    options = [("grpc.enable_retries", 1), ("grpc.service_config", policy)]
    with grpc.insecure_channel(address, options=options) as channel:
        unary = channel.unary_unary("/oracle.End/Probe")

        def result(future):
            try:
                assert future.result() == b"\x0a\x02ok"
                return 0
            except grpc.RpcError as exc:
                assert exc.code() == grpc.StatusCode.UNAVAILABLE and exc.details() == "outage", exc
                return 14

        codes = []
        for first in range(0, DOWN, WIDTH):
            calls = [unary.future(request(i), timeout=5) for i in range(first, first + WIDTH)]
            codes.extend(map(result, calls))
        codes.extend(result(unary.future(request(i), timeout=5)) for i in range(DOWN, LAST + 1))
        return codes


def capture(name, binary, limited, pushback, *, max_tokens=16):
    import grpc
    from oracle import SERVICE, config

    settings = config("repeat-eof")
    settings["methodConfig"][0]["retryPolicy"]["maxBackoff"] = "0.025s"
    if limited:
        settings["retryThrottling"]["maxTokens"] = max_tokens
    else:
        del settings["retryThrottling"]
    policy = json.dumps(settings)
    lock = threading.Lock()
    calls = [[] for _ in range(LAST + 1)]
    gates = [threading.Barrier(WIDTH) for _ in range(WAVES)]
    start = time.monotonic_ns()

    def handle(payload, context):
        i = int(payload[2:])
        assert 0 <= i <= LAST and payload == request(i)
        previous = [v for k, v in context.invocation_metadata() if k == "grpc-previous-rpc-attempts"]
        assert len(previous) <= 1
        with lock:
            retry = bool(calls[i])
            event = [previous[0] if previous else None, time.monotonic_ns() - start]
            calls[i].append(event)
        try:
            if i < DOWN and not retry:
                gates[i // WIDTH].wait(timeout=4)
            if i < DOWN or (i in (HALF, LAST) and not retry):
                if pushback:
                    context.set_trailing_metadata((("grpc-retry-pushback-ms", "25"),))
                context.abort(grpc.StatusCode.UNAVAILABLE, "outage")
            return b"\x0a\x02ok"
        finally:
            event.append(time.monotonic_ns() - start)

    row = dict(client=name, limited=limited, pushback=pushback, calls=calls)
    with ThreadPoolExecutor(max_workers=WIDTH + 1) as pool, socket.socket() as listener:
        service = grpc.server(pool)
        service.add_generic_rpc_handlers([grpc.method_handlers_generic_handler(
            SERVICE, {"Probe": grpc.unary_unary_rpc_method_handler(handle)})])
        port = service.add_insecure_port("127.0.0.1:0")
        assert port
        service.start()
        try:
            listener.bind(("127.0.0.1", 0))
            listener.listen(2)
            listener.settimeout(6)
            stop = threading.Event()
            relay = pool.submit(forward, listener, ("127.0.0.1", port), stop)
            address = f"127.0.0.1:{listener.getsockname()[1]}"
            try:
                if binary is None:
                    row["codes"] = grpcio_client(address, policy)
                else:
                    lines = subprocess.check_output([binary, address, policy], text=True, timeout=20).splitlines()
                    row["codes"] = json.loads(lines[0])
                    if name == "native":
                        row["stats"] = list(map(int, lines[1].split()))
            finally:
                stop.set()
                row["wire"] = relay.result(timeout=7)
        finally:
            service.stop(0).wait()
    return row


def check(row):
    calls, codes = row["calls"], row["codes"]
    limited = row["limited"]
    assert len(calls) == len(codes) == LAST + 1
    missing = sum(not c for c in calls)
    assert not missing, f"{missing} calls never reached a handler"
    assert codes == [14 if i < DOWN or (limited and i == HALF) else 0 for i in range(LAST + 1)]
    gaps = []
    for i, attempts in enumerate(calls):
        assert 1 <= len(attempts) <= 3, (i, attempts)
        assert [a[0] for a in attempts] == [None, "1", "2"][:len(attempts)], (i, attempts)
        assert all(0 <= begin <= end for _, begin, end in attempts)
        for earlier, later in zip(attempts, attempts[1:]):
            gap = later[1] - earlier[2]
            assert gap >= 0, (i, attempts)
            if i < DOWN:
                gaps.append(gap)
        if i >= DOWN:
            assert len(attempts) == 1 + (i == LAST or (i == HALF and not limited))
    # At equal times count a completed handler before the next entry.
    events = sorted((t, delta) for call in calls for _, begin, end in call
                    for t, delta in ((begin, 1), (end, -1)))
    active = peak = 0
    for _, delta in events:
        active += delta
        peak = max(active, peak)
    assert active == 0 and peak == WIDTH
    for i in range(DOWN + 1, LAST + 1):
        assert calls[i - 1][-1][2] <= calls[i][0][1]
    waves = []
    for first in range(0, DOWN, WIDTH):
        wave = calls[first:first + WIDTH]
        assert max(c[0][1] for c in wave) <= min(c[0][2] for c in wave)
        following = calls[first + WIDTH:first + 2 * WIDTH]
        assert max(c[-1][2] for c in wave) <= min(c[0][1] for c in following)
        waves.append(sum(map(len, wave)))
    assert waves == ([15, 8, 8, 8] if limited else [24] * WAVES), waves
    total = sum(map(len, calls))
    wire = row["wire"]
    assert wire["requests"] == total
    assert wire["request_data"] == total * 9
    assert wire["response_data"] == codes.count(0) * 9
    assert wire["request_bytes"] >= len(PREFACE) + wire["request_data"] + 9 * total
    assert wire["response_bytes"] >= wire["response_data"] + 9 * total
    if row["client"] == "native":
        retries, blocked, delayed = row["stats"]
        assert retries == total - len(calls)
        assert delayed == (retries if row["pushback"] else 0)
        assert blocked == (sum(len(c) < 3 for c in calls[:DOWN]) + 1 if limited else 0)
    first_retries = [a[1][1] for a in calls[:WIDTH] if len(a) > 1]
    assert len(first_retries) == (WIDTH - 1 if limited else WIDTH)
    return dict(waves=waves, starts=total, payload=4 * total, missing=missing, peak=peak,
                spread_ms=round((max(first_retries) - min(first_retries)) / 1e6, 2),
                retry_min_ms=round(min(gaps) / 1e6, 2), retry_max_ms=round(max(gaps) / 1e6, 2),
                # Keep the end point fixed even when the earlier probe also retries.
                recovery_ms=round((calls[LAST][1][1] - calls[DOWN][0][1]) / 1e6, 2))


def cases():
    # Rotate clients, reverse policy order in the middle repetition.
    policies = [(False, False), (False, True), (True, False), (True, True)]
    for shift in range(len(CLIENTS)):
        for limited, pushback in (policies[::-1] if shift == 1 else policies):
            for name in CLIENTS[shift:] + CLIENTS[:shift]:
                yield name, limited, pushback


def run(native, go, *, control=False):
    sys.path.insert(0, str(HERE.parent / "grpc-a6-stream-throttle-20261207"))
    binaries = dict(zip(CLIENTS, [native, go, None], strict=True))
    if control:
        for name, binary in binaries.items():
            row = capture(name, binary, True, True, max_tokens=12)
            waves = [sum(map(len, row["calls"][i:i+WIDTH])) for i in range(0, DOWN, WIDTH)]
            assert waves == [13, 8, 8, 8] and row["codes"][HALF] == 0
            try:
                check(row)
            except AssertionError:
                print(name, waves, "smaller budget rejected by the 16-token checks")
            else:
                raise AssertionError("undetected policy change")
        return
    rows = []
    for name, limited, pushback in cases():
        row = capture(name, binaries[name], limited, pushback)
        check(row)
        rows.append(row)
    return rows


def report(rows):
    groups = {}
    for key, row in zip(cases(), rows, strict=True):
        assert key == (row["client"], row["limited"], row["pushback"])
        groups.setdefault(key, []).append((check(row), row["wire"]))
    print("client    throttle  delay       waves          total  missed  peak  payload  up/down bytes"
          "  retry gap range ms  spread ms  recovery ms")
    for (name, limited, pushback), runs in groups.items():
        def med(key, index=0):
            return median(pair[index][key] for pair in runs)
        policy = "pushback" if pushback else "backoff"
        c = runs[0][0]
        lo = min(values["retry_min_ms"] for values, _ in runs)
        hi = max(values["retry_max_ms"] for values, _ in runs)
        print(f"{name:9} {'on' if limited else 'off':9} {policy:10} {str(c['waves']):15}"
              f" {c['starts']:5} {c['missing']:6} {c['peak']:5} {c['payload']:8}"
              f" {med('request_bytes', 1):6}/{med('response_bytes', 1):<6}"
              f" {lo:8.2f}–{hi:<8.2f} {med('spread_ms'):10.2f} {med('recovery_ms'):12.2f}")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("enable Python assertions")
    if len(sys.argv) == 5 and sys.argv[1] == "--capture":
        records = run(sys.argv[2], sys.argv[3])
        report(records)
        with Path(sys.argv[4]).open("xb") as out:
            out.write(gzip.compress(json.dumps(records, separators=(",", ":")).encode(), mtime=0))
    elif len(sys.argv) == 4 and sys.argv[1] == "--control":
        run(sys.argv[2], sys.argv[3], control=True)
    elif len(sys.argv) <= 2:
        path = Path(sys.argv[1]) if len(sys.argv) == 2 else READBACK
        report(json.loads(gzip.decompress(path.read_bytes())))
    else:
        raise SystemExit("usage: outage.py [--capture NATIVE GO_CLIENT OUTPUT.gz | --control NATIVE GO_CLIENT | INPUT.gz]")
