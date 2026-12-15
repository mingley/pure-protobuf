"""Compare scheduled unary retries on one or two channels to the same address."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
from pathlib import Path
import select
import socket
import subprocess
import sys
import threading
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "grpc-outage-retry"))
import outage

CLIENTS = outage.CLIENTS
COUNT, FAILURES, INTERVAL = 64, 32, 6000
PROBES = (48, 49, 62, 63)
WARM = (98, 99)
OK, DEADLINE, REJECTED, UNAVAILABLE, EXPIRED = 0, 4, 8, 14, -1


def schedule(control):
    # Offer offset, deadline budget from that offset, and injected hold in µs, then wire ID.
    plan = [[i * INTERVAL, 750_000, 0, i] for i in range(COUNT)]
    if control:
        plan[0][1] = 65_000  # The server asks for 120 ms of pushback after this failure.
        plan[12][1:3] = [6000, 18000]  # Expires in the generator, without a send.
        plan[16][2] = 18000  # Late, still sent.
        plan[20][3] = 120  # Five protobuf bytes exceed the four-byte client send cap.
    return plan


def python_client(address, policy, count, plan):
    import grpc

    with ExitStack() as stack:
        opts = [("grpc.enable_retries", 1), ("grpc.service_config", policy),
                ("grpc.use_local_subchannel_pool", 1), ("grpc.max_send_message_length", 4)]
        clients = [stack.enter_context(grpc.insecure_channel(address, options=opts))
                   .unary_unary("/oracle.End/Probe") for _ in range(count)]

        def send(i, timeout):
            try:
                payload = outage.request(i) if i < 100 else b'\x0a\x03120'
                assert clients[i % count](payload, timeout=timeout) == b"\x0a\x02ok"
                return OK
            except grpc.RpcError as exc:
                if exc.code() == grpc.StatusCode.DEADLINE_EXCEEDED:
                    return DEADLINE
                if exc.code() == grpc.StatusCode.RESOURCE_EXHAUSTED:
                    return REJECTED
                assert exc.code() == grpc.StatusCode.UNAVAILABLE and exc.details() == "outage", exc
                return UNAVAILABLE

        for i in WARM:
            assert send(i, 3) == OK

        def now():
            return (time.monotonic_ns() - start) // 1000

        def task(i, queued, deadline, hold):
            if hold:
                time.sleep(hold / 1e6)
            dispatch = now()
            if dispatch >= deadline:
                return [queued, -1, now(), EXPIRED]
            code = send(i, (deadline - dispatch) / 1e6)
            return [queued, dispatch, now(), code]

        calls = []
        with ThreadPoolExecutor(max_workers=24) as pool:
            start = time.monotonic_ns()
            for offset, budget, hold, i in plan:
                delay = offset - now()
                if delay > 0:
                    time.sleep(delay / 1e6)
                calls.append(pool.submit(task, i, now(), offset + budget, hold))
            return [f.result() for f in calls]


def streams(data):
    """Parse the small, unpadded gRPC messages used here, retaining header-only resets."""
    pos = 0
    frames = {}
    while pos + 9 <= len(data):
        size = int.from_bytes(data[pos:pos + 3], "big")
        end = pos + 9 + size
        if end > len(data):
            break  # Only an incomplete teardown frame may follow the checked calls.
        kind, flags = data[pos + 3:pos + 5]
        sid = int.from_bytes(data[pos + 5:pos + 9], "big")
        body = bytes(data[pos + 9:end])
        pos = end
        if kind not in (0, 1, 3):
            continue
        assert sid % 2
        if kind == 1:
            assert flags & 4  # Small HEADERS always fit without CONTINUATION.
            frames.setdefault(sid, [b"", None])
        payload, status = frames[sid]
        assert status is None
        if kind == 3:
            assert not payload and body == b"\x00\x00\x00\x08"  # CANCEL
            status = "cancel"
        elif flags & 1:
            status = "end"
        if kind == 0:
            assert not flags & 8
            payload += body
        frames[sid] = [payload, status]
    assert all(status for _, status in frames.values())
    return frames


def connection(up, down):
    assert up.startswith(outage.PREFACE)
    requests = streams(up[len(outage.PREFACE):])
    replies = streams(down)
    resets = [sid for sid, (_, status) in requests.items() if status == "cancel"]
    assert set(requests) - set(resets) == set(replies)
    messages = []
    prefix = b"\x00\x00\x00\x00\x04"
    for sid, (reply, status) in replies.items():
        request = requests[sid][0]
        i = int(request[-2:])
        assert request == prefix + outage.request(i)
        assert status == "end" and reply in (b"", prefix + b"\x0a\x02ok")
        messages.append([sid, i, bool(reply)])
    return dict(messages=messages, resets=resets, up=len(up), down=len(down))


def relay(listener, target, stop):
    """Count both HTTP/2 directions and map each connection to its server-side peer."""
    pairs, buffers = {}, {}
    with ExitStack() as stack:
        while not stop.is_set():
            ready, _, _ = select.select([listener, *pairs], [], [], 0.05)
            for src in ready:
                if src is listener:
                    client = stack.enter_context(listener.accept()[0])
                    server = stack.enter_context(socket.create_connection(target, timeout=3))
                    for sock in (client, server):
                        sock.settimeout(3)
                        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                    port = server.getsockname()[1]
                    assert port not in buffers
                    up, down = buffers[port] = (bytearray(), bytearray())
                    pairs[client], pairs[server] = (server, up), (client, down)
                    continue
                dst, data = pairs[src]
                try:
                    chunk = src.recv(65536)
                    if chunk:
                        dst.sendall(chunk)
                        data.extend(chunk)
                        continue
                except (ConnectionResetError, BrokenPipeError):
                    pass  # Check all END_STREAMs and outcomes even on a teardown reset.
                del pairs[src]
    return {str(port): connection(up, down) for port, (up, down) in buffers.items()}


def capture(name, binary, count, pushback, control):
    import grpc
    sys.path.insert(0, str(HERE.parent / "grpc-a6-stream-throttle-20261207"))
    from oracle import SERVICE, config

    plan = schedule(control)
    settings = config("repeat-eof")
    settings["methodConfig"][0]["retryPolicy"]["maxBackoff"] = "0.025s"
    settings["retryThrottling"]["maxTokens"] = 16
    policy = json.dumps(settings)
    events = []
    lock = threading.Lock()
    origin = time.monotonic_ns()

    def tick():
        return (time.monotonic_ns() - origin) // 1000

    def handle(payload, context):
        i = int(payload[2:])
        assert payload == outage.request(i) and (i in WARM or 0 <= i < COUNT)
        previous = [v for k, v in context.invocation_metadata() if k == "grpc-previous-rpc-attempts"]
        assert len(previous) <= 1
        port = context.peer().rsplit(":", 1)[1]
        failed = i < FAILURES or (i in PROBES and not previous)
        delay = (120 if control and i == 0 else 25) if failed and pushback else None
        with lock:
            event = [i, port, previous[0] if previous else None, tick(),
                     UNAVAILABLE if failed else OK, delay]
            events.append(event)
        try:
            if i not in WARM:
                time.sleep(0.010)
            if failed:
                if delay:
                    context.set_trailing_metadata((("grpc-retry-pushback-ms", str(delay)),))
                context.abort(grpc.StatusCode.UNAVAILABLE, "outage")
            return b"\x0a\x02ok"
        finally:
            event.append(tick())

    with ThreadPoolExecutor(max_workers=25) as pool, socket.socket() as listener:
        service = grpc.server(pool)
        service.add_generic_rpc_handlers([grpc.method_handlers_generic_handler(
            SERVICE, {"Probe": grpc.unary_unary_rpc_method_handler(handle)})])
        port = service.add_insecure_port("127.0.0.1:0")
        assert port
        listener.bind(("127.0.0.1", 0))
        listener.listen(4)
        address = f"127.0.0.1:{listener.getsockname()[1]}"
        service.start()
        stop = threading.Event()
        try:
            pipe = pool.submit(relay, listener, ("127.0.0.1", port), stop)
            try:
                if binary is None:
                    calls = python_client(address, policy, count, plan)
                else:
                    arg = ";".join(",".join(map(str, p)) for p in plan)
                    calls = json.loads(subprocess.check_output(
                        [binary, address, policy, str(count), arg], timeout=8))
            finally:
                stop.set()
                wire = pipe.result(timeout=5)
        finally:
            service.stop(0).wait()
    return dict(client=name, channels=count, pushback=pushback, control=control,
                plan=plan, calls=calls, wire=wire, handlers=events)
