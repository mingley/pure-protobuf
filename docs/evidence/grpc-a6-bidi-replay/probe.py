"""Compare public bidirectional RPC clients on loopback. Run with Python 3.12."""
import argparse
import asyncio
import json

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
A, B, EARLY, OK = b"\x0a\x01a", b"\x0a\x01b", b"\x0a\x05early", b"\x0a\x02ok"


async def python_client(address, gate_port, producer, config):
    events = []
    reader, writer = await asyncio.open_connection(HOST, gate_port)
    options = (("grpc.enable_retries", 1), ("grpc.service_config", config))
    try:
        async with grpc.aio.insecure_channel(address, options=options) as channel:
            call = channel.stream_stream(PATH)(timeout=8)
            await call.write(A)
            assert await reader.readexactly(1) == b"B"
            await call.write(B)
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
            try:
                async for reply in call:
                    events.append({EARLY: "early", OK: "ok"}[reply])
                    if reply == EARLY:
                        writer.write(b"M")
                        await writer.drain()
            except grpc.aio.AioRpcError as exc:
                assert (exc.code(), exc.details()) == (grpc.StatusCode.UNAVAILABLE, "scripted")
            events.append((await call.code()).name)
    finally:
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


async def forward(reader, writer, request, streams):
    """Forward the original bytes, recording request DATA and frame boundaries."""
    try:
        if request:
            writer.write(await reader.readexactly(24))  # client connection preface
        while True:
            header = await reader.readexactly(9)
            body = await reader.readexactly(int.from_bytes(header[:3]))
            kind, flags = header[3:5]
            stream = int.from_bytes(header[5:]) & 0x7fffffff
            if kind in (0, 1):  # DATA, HEADERS
                trace, data = streams.setdefault(stream, ([], bytearray()))
                if request:
                    if kind == 0:
                        assert not flags & 8  # no padding in these clients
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
    except (asyncio.IncompleteReadError, ConnectionError) as exc:
        # A client may close its TCP connection immediately after the final
        # status. Reject truncated frames and disconnects on any active RPC.
        if isinstance(exc, asyncio.IncompleteReadError) and exc.partial:
            raise
        if not streams or any(trace[-1:] != ["terminal"] for trace, _ in streams.values()):
            raise
    finally:
        writer.close()


async def run(driver, producer, failure, policy):
    attempts, streams = [], {}
    gate = asyncio.get_running_loop().create_future()

    async def bidi(requests, context):
        previous = [v for k, v in context.invocation_metadata() if k == "grpc-previous-rpc-attempts"]
        assert previous == ([] if not attempts else ["1"]) and len(attempts) < 2
        row = dict(previous=previous[0] if previous else None, messages=[])
        attempts.append(row)
        reader, writer = await gate
        assert await anext(requests) == A
        row["messages"].append("a")
        if len(attempts) == 1:
            writer.write(b"B")
            await writer.drain()
        assert await anext(requests) == B
        row["messages"].append("b")
        if producer == "closed":
            assert await anext(requests, None) is None
        if len(attempts) == 2:
            await context.write(OK)
            return
        if failure == "headers":
            await context.send_initial_metadata((("x-stage", "open"),))
            assert await reader.readexactly(1) == b"H"
        elif failure == "message":
            await context.write(EARLY)
            assert await reader.readexactly(1) == b"M"
        await context.abort(grpc.StatusCode.UNAVAILABLE, "scripted")

    server = grpc.aio.server()
    server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler(
        "oracle.Input", {"Bidi": grpc.stream_stream_rpc_method_handler(bidi)},
    ),))
    port = server.add_insecure_port(f"{HOST}:0")
    await server.start()
    connections = []

    async def relay(reader, writer):
        connections.append(writer)
        incoming, outgoing = await asyncio.open_connection(HOST, port)
        async with asyncio.TaskGroup() as pair:
            pair.create_task(forward(reader, outgoing, True, streams))
            pair.create_task(forward(incoming, writer, False, streams))

    try:
        async with asyncio.TaskGroup() as tasks:
            async with (
                await asyncio.start_server(lambda r, w: gate.set_result((r, w)), HOST, 0) as sync,
                await asyncio.start_server(lambda r, w: tasks.create_task(relay(r, w)), HOST, 0) as proxy,
            ):
                address = f"{HOST}:{proxy.sockets[0].getsockname()[1]}"
                try:
                    gate_port = sync.sockets[0].getsockname()[1]
                    events = await client(driver, address, gate_port, producer, CONFIG if policy else "{}")
                finally:
                    if gate.done() and not gate.cancelled():
                        gate.result()[1].close()
    finally:
        await server.stop(0)

    assert len(connections) == 1 and len(streams) == len(attempts)
    for attempt, (trace, data) in zip(attempts, streams.values(), strict=True):
        # Check the entire input even when the producer stays open and the
        # server returns immediately after reading the second message.
        assert data == b"".join(b"\x00" + len(v).to_bytes(4) + v for v in (A, B))
        attempt["half_closed"] = trace[0] == "end"
        attempt["response"] = [event for event in trace if event != "end"]
        assert trace == (["end"] if producer == "closed" else []) + attempt["response"]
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
