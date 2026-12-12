"""Compare bidirectional and client-streaming RPCs on loopback. Run with Python 3.12."""
import argparse
import asyncio
import json
from time import monotonic_ns

import grpc

from replay import CASES, check

HOST = "127.0.0.1"
PATH = "/oracle.Input/Bidi"
CONFIG = json.dumps({"methodConfig": [{
    "name": [{"service": "oracle.Input", "method": "Bidi"}],
    "retryPolicy": {
        "maxAttempts": 2, "initialBackoff": "0.025s", "maxBackoff": "0.025s",
        "backoffMultiplier": 1, "retryableStatusCodes": ["UNAVAILABLE"],
    },
}]})
# One string in field 1 for both message types.
A, B, C = b"\x0a\x01a", b"\x0a\x01b", b"\x0a\x01c"
EARLY, OK = b"\x0a\x05early", b"\x0a\x02ok"


def framed(value):
    return b"\x00" + len(value).to_bytes(4) + value


AB = framed(A) + framed(B)
ABC = AB + framed(C)


async def late_write(call, reader, origin):
    assert await reader.readexactly(1) == b"C"
    start = monotonic_ns() - origin
    try:
        await call.write(C)
    except asyncio.InvalidStateError:
        end = monotonic_ns() - origin
        assert call.done()
        outcome = "finished"
    except grpc.aio.AioRpcError as exc:
        end = monotonic_ns() - origin
        assert (exc.code(), exc.details()) in (
            (grpc.StatusCode.UNAVAILABLE, "scripted"),
            (grpc.StatusCode.INTERNAL, "Internal error from Core"),
        )
        outcome = exc.code().name.lower()
    else:
        end = monotonic_ns() - origin
        outcome = "accepted"
        await call.done_writing()
    return outcome, start, end


async def python_upload(channel, reader):
    call = channel.stream_unary("/oracle.Input/Upload")(timeout=8)
    await call.write(A)
    assert await reader.readexactly(1) == b"B"
    await call.write(B)
    write, _, _ = await late_write(call, reader, monotonic_ns())
    try:
        assert await call == OK
        read = "OK"
    except grpc.aio.AioRpcError as exc:
        assert (exc.code(), exc.details()) in (
            (grpc.StatusCode.UNAVAILABLE, "scripted"),
            (grpc.StatusCode.INTERNAL, "Internal error from Core"),
        )
        read = exc.code().name
    return [write, read, (await call.code()).name]


async def python_client(address, gate_port, producer, config):
    events = []
    reader, writer = await asyncio.open_connection(HOST, gate_port)
    options = (("grpc.enable_retries", 1), ("grpc.service_config", config))
    late = None
    try:
        async with grpc.aio.insecure_channel(address, options=options) as channel:
            if producer == "upload":
                return await python_upload(channel, reader)
            call = channel.stream_stream(PATH)(timeout=8)
            await call.write(A)
            assert await reader.readexactly(1) == b"B"
            origin = monotonic_ns()
            await call.write(B)
            if producer == "late":
                late = asyncio.create_task(late_write(call, reader, origin))
            if producer == "closed":
                await call.done_writing()
            initial = await call.initial_metadata()
            events.append("metadata-returned" if initial else "empty-metadata")
            stage = initial.get("x-stage")
            if stage is not None:
                assert stage == "open"
                events.append("headers")
                writer.write(b"H")
                await writer.drain()
            read_status = "OK"
            try:
                async for reply in call:
                    events.append({EARLY: "early", OK: "ok"}[reply])
                    if reply == EARLY:
                        writer.write(b"M")
                        await writer.drain()
            except grpc.aio.AioRpcError as exc:
                read_status = exc.code().name
                if late is not None and stage == "open" and exc.code() == grpc.StatusCode.INTERNAL:
                    # grpcio can surface the concurrent write error on the read side.
                    assert exc.details() == "Internal error from Core"
                else:
                    assert (exc.code(), exc.details()) == (grpc.StatusCode.UNAVAILABLE, "scripted")
            # A racing write can set a local error. Keep the read result
            # and sample call.code() only after the writer has finished.
            result = await late if late is not None else None
            events.append((await call.code()).name)
            if result is not None:
                outcome, start, end = result
                events.append(f"write {outcome} {start} {end} {read_status}")
    finally:
        if late is not None:
            if not late.done():
                late.cancel()
            await asyncio.gather(late, return_exceptions=True)
        writer.close()
    return events


async def client(driver, address, gate_port, producer, config):
    if driver == "grpcio":
        return await python_client(address, gate_port, producer, config)
    proc = await asyncio.create_subprocess_exec(
        driver, address, f"{HOST}:{gate_port}", producer, config,
        stdout=asyncio.subprocess.PIPE,
    )
    try:
        stdout, _ = await proc.communicate()
    finally:
        if proc.returncode is None:
            proc.kill()
            await proc.wait()
    assert proc.returncode == 0
    return stdout.decode().splitlines()


async def release_c(gate, timing, rejected=None):
    if rejected is not None:
        await rejected.wait()
        # Pause the application writer alone. Both frame relays keep running.
        await asyncio.sleep(0.250)
    _, control = await gate
    timing["release_c"] = monotonic_ns()
    control.write(b"C")
    await control.drain()


async def forward(reader, writer, request, streams, timing, gate, rejected=None):
    """Forward the original bytes, recording request DATA and frame boundaries."""
    try:
        if request:
            writer.write(await reader.readexactly(24))  # client connection preface
        while True:
            header = await reader.readexactly(9)
            kind, flags = header[3:5]
            stream = int.from_bytes(header[5:]) & 0x7fffffff
            if timing is not None and request and kind == 1 and streams and stream not in streams:
                # Observe the replacement frame header before reading its payload.
                timing["replacement"] = monotonic_ns()
            body = await reader.readexactly(int.from_bytes(header[:3]))
            if kind in (0, 1):  # DATA, HEADERS
                trace, data = streams.setdefault(stream, ([], bytearray()))
                if request:
                    if kind == 0:
                        assert not flags & 8  # no padding in these clients
                        if timing is not None and len(data) <= len(AB) < len(data) + len(body):
                            trace.append("c")
                        data.extend(body)
                    if flags & 1:
                        trace.append("end")
                else:
                    if kind == 1:
                        trace.append("terminal" if flags & 1 else "headers")
                    elif body:
                        trace.append("data")
            writer.write(header + body)
            await writer.drain()
            if (timing is not None and not request and kind == 1 and flags & 1
                    and "release_c" not in timing):
                # Only release the write after forwarding the entire rejection.
                assert flags & 4  # END_HEADERS
                if rejected is None:
                    await release_c(gate, timing)
                else:
                    timing["rejected"] = monotonic_ns()
                    rejected.set()
    except (asyncio.IncompleteReadError, ConnectionError) as exc:
        # A client may close its TCP connection immediately after the final
        # status. Reject truncated frames and disconnects on any active RPC.
        if isinstance(exc, asyncio.IncompleteReadError) and exc.partial:
            raise
        if not streams or any("terminal" not in trace for trace, _ in streams.values()):
            raise
    finally:
        writer.close()


async def run(driver, producer, failure, policy, *, idle=False):
    attempts, streams = [], {}
    upload = producer == "upload"
    if idle:
        assert upload and failure == "trailers" and policy
    timing = {} if producer in ("late", "upload") else None
    gate = asyncio.get_running_loop().create_future()

    async def handle(requests, context):
        previous = [v for k, v in context.invocation_metadata() if k == "grpc-previous-rpc-attempts"]
        assert previous == ([] if not attempts else ["1"]) and len(attempts) < 2
        row = dict(previous=previous[0] if previous else None, messages=[])
        attempts.append(row)
        reader, writer = await gate
        assert await anext(requests) == A
        row["messages"].append("a")
        if len(attempts) == 1:
            if timing is not None:
                timing["release_b"] = monotonic_ns()
            writer.write(b"B")
            await writer.drain()
        assert await anext(requests) == B
        row["messages"].append("b")
        if timing is not None:
            if len(attempts) == 1:
                timing["received_b"] = monotonic_ns()
            else:
                if idle:
                    timing["prefix_read"] = monotonic_ns()
                # Never send the winning response until the new input arrives.
                assert await anext(requests) == C
                row["messages"].append("c")
        if producer == "closed" or (timing is not None and len(attempts) == 2):
            assert await anext(requests, None) is None
        if len(attempts) == 2:
            if upload:
                return OK
            await context.write(OK)
            return
        if failure == "headers":
            await context.send_initial_metadata((("x-stage", "open"),))
            if not upload:
                assert await reader.readexactly(1) == b"H"
        elif failure == "message":
            await context.write(EARLY)
            assert await reader.readexactly(1) == b"M"
        await context.abort(grpc.StatusCode.UNAVAILABLE, "scripted")

    if upload:
        assert failure in ("headers", "trailers")
        method = "Upload"
        handler = grpc.stream_unary_rpc_method_handler(handle)
    else:
        method = "Bidi"
        handler = grpc.stream_stream_rpc_method_handler(handle)
    config = json.loads(CONFIG) if policy else {}
    if policy:
        config["methodConfig"][0]["name"][0]["method"] = method
    server = grpc.aio.server()
    server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler(
        "oracle.Input", {method: handler},
    ),))
    port = server.add_insecure_port(f"{HOST}:0")
    await server.start()
    connections = []

    async def relay(reader, writer):
        connections.append(writer)
        incoming, outgoing = await asyncio.open_connection(HOST, port)
        async with asyncio.TaskGroup() as pair:
            rejected = asyncio.Event() if idle else None
            if idle:
                pair.create_task(release_c(gate, timing, rejected))
            pair.create_task(forward(reader, outgoing, True, streams, timing, gate))
            pair.create_task(forward(incoming, writer, False, streams, timing, gate, rejected))

    try:
        async with asyncio.TaskGroup() as tasks:
            async with (
                await asyncio.start_server(lambda r, w: gate.set_result((r, w)), HOST, 0) as sync,
                await asyncio.start_server(lambda r, w: tasks.create_task(relay(r, w)), HOST, 0) as proxy,
            ):
                address = f"{HOST}:{proxy.sockets[0].getsockname()[1]}"
                try:
                    gate_port = sync.sockets[0].getsockname()[1]
                    events = await client(driver, address, gate_port, producer, json.dumps(config))
                finally:
                    if gate.done() and not gate.cancelled():
                        gate.result()[1].close()
    finally:
        await server.stop(0)

    assert len(connections) == 1 and len(streams) == len(attempts)
    for attempt, (trace, data) in zip(attempts, streams.values(), strict=True):
        # Check the entire input even when the producer stays open and the
        # server returns immediately after reading the second message.
        if timing is not None:
            assert data in (AB, ABC)
            attempt["wire"] = "ab" if data == AB else "abc"
            attempt["trace"] = trace
            continue
        assert data == AB
        attempt["half_closed"] = trace[0] == "end"
        attempt["response"] = [event for event in trace if event != "end"]
        assert trace == (["end"] if producer == "closed" else []) + attempt["response"]
    if upload:
        write, *read, status = events
        assert len(read) == int(driver == "grpcio") and "release_c" in timing
        # Each upload driver verifies the sole response payload before reporting OK.
        row = dict(failure=failure, policy=policy, attempts=attempts, write=write,
                   reply="ok" if status == "OK" else None, status=status)
        if read:
            row["read_status"] = read[0]
        if idle:
            row["idle_ns"] = {key: timing[key] - timing["rejected"]
                              for key in ("replacement", "prefix_read", "release_c") if key in timing}
        return row
    if timing is not None:
        tag, outcome, start, end, *read = events.pop().split()
        assert tag == "write" and len(read) == int(driver == "grpcio")
        origin = timing.pop("release_b")
        times = {k: v - origin for k, v in timing.items()}
        times.update(start=int(start), finish=int(end))
        return dict(failure=failure, write=outcome, ns=times, attempts=attempts,
                    initial=events[0], published=events[1:-1], status=events[-1],
                    **({"read_status": read[0]} if read else {}))
    return dict(producer=producer, failure=failure, policy=policy, attempts=attempts,
                initial=events[0], published=events[1:-1], status=events[-1])


async def main():
    if not __debug__ or grpc.__version__ != "1.84.0":
        raise RuntimeError("use Python with assertions enabled and grpcio 1.84.0")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("driver", help="grpcio or the path to a client executable")
    args = parser.parse_args()
    for producer, failure, policy in CASES:
        async with asyncio.timeout(15):
            row = await run(args.driver, producer, failure, policy)
        check(row)
        print(json.dumps(row), flush=True)


if __name__ == "__main__":
    asyncio.run(main())
