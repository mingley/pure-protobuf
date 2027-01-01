#!/usr/bin/env python3
"""The gRPC C core end of grpc-peer-stress.py, through Python's grpcio.

Arguments and cases are those of pbrs-grpc/examples/peer_stress.rs.
"""

import asyncio
import signal
import sys
import time
from pathlib import Path

import grpc
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory

ROOT = Path(__file__).resolve().parent.parent
LIMIT = 4 << 20
SIZES = [0, 1, 16 << 10, 64 << 10, 300 << 10, 1 << 20, LIMIT - 1024]
INITIAL, TRAILING = "x-grpc-test-echo-initial", "x-grpc-test-echo-trailing-bin"
Code = grpc.StatusCode


def load():
    pool = descriptor_pool.DescriptorPool()
    files = descriptor_pb2.FileDescriptorSet()
    files.ParseFromString((ROOT / "pbrs-grpc/proto/grpc_testing_test.fds").read_bytes())
    for file in files.file:
        pool.Add(file)
    return pool.FindServiceByName("grpc.testing.TestService")


SERVICE = load()
METHODS = {
    m.name: (
        ("stream" if m.client_streaming else "unary")
        + "_"
        + ("stream" if m.server_streaming else "unary"),
        message_factory.GetMessageClass(m.input_type),
        message_factory.GetMessageClass(m.output_type),
    )
    for m in SERVICE.methods
}
Simple, SimpleReply = METHODS["UnaryCall"][1:]
Out, OutReply = METHODS["StreamingOutputCall"][1:]
In, InReply = METHODS["StreamingInputCall"][1:]


def parse(text):
    return dict(part.partition("=")[::2] for part in text.split(","))


def tls_file(name):
    return (ROOT / "pbrs-grpc/tests/tls_data" / name).read_bytes()


def plan(count, size, interval=0.0, up=0):
    request = Out()
    for _ in range(count):
        request.response_parameters.add(size=size, interval_us=int(interval * 1e6))
    if up:
        request.payload.body = bytes(up)
    return request


def upload(size):
    request = In()
    request.payload.body = bytes(size)
    return request


# Server


async def echo(request_metadata, context):
    for key, value in request_metadata or ():
        if key == INITIAL:
            await context.send_initial_metadata(((INITIAL, value),))
        elif key == TRAILING:
            context.set_trailing_metadata(((TRAILING, value),))


def code_of(number):
    return next(code for code in Code if code.value[0] == number)


async def unary_call(request, context):
    await echo(context.invocation_metadata(), context)
    if request.response_status.code:
        await context.abort(
            code_of(request.response_status.code), request.response_status.message
        )
    reply = SimpleReply()
    reply.payload.body = bytes(request.response_size)
    return reply


async def empty_call(_request, _context):
    return METHODS["EmptyCall"][2]()


async def answer(request, context):
    if request.response_status.code:
        await context.abort(
            code_of(request.response_status.code), request.response_status.message
        )
    for one in request.response_parameters:
        if one.interval_us:
            await asyncio.sleep(one.interval_us / 1e6)
        reply = OutReply()
        reply.payload.body = bytes(one.size)
        yield reply


async def streaming_output(request, context):
    async for reply in answer(request, context):
        yield reply


async def streaming_input(requests, _context):
    total = 0
    async for request in requests:
        total += len(request.payload.body)
    return InReply(aggregated_payload_size=total)


async def full_duplex(requests, context):
    await echo(context.invocation_metadata(), context)
    async for request in requests:
        async for reply in answer(request, context):
            yield reply


async def serve(port, mode):
    options = [("grpc.so_reuseport", 0)]
    if "age" in mode:
        options.append(("grpc.max_connection_age_ms", int(mode["age"])))
    if "streams" in mode:
        options.append(("grpc.max_concurrent_streams", int(mode["streams"])))
    if "ping" in mode:
        options.append(("grpc.keepalive_time_ms", int(mode["ping"])))
    if "permit" in mode:
        options += [
            ("grpc.http2.min_ping_interval_without_data_ms", int(mode["permit"])),
            ("grpc.keepalive_permit_without_calls", 1),
        ]
    server = grpc.aio.server(
        options=options,
        compression=grpc.Compression.Gzip if "gzip" in mode else None,
    )
    handlers = {
        "UnaryCall": unary_call,
        "EmptyCall": empty_call,
        "StreamingOutputCall": streaming_output,
        "StreamingInputCall": streaming_input,
        "FullDuplexCall": full_duplex,
    }
    table = {}
    for name, handler in handlers.items():
        shape, request, reply = METHODS[name]
        table[name] = getattr(grpc, f"{shape}_rpc_method_handler")(
            handler, request.FromString, reply.SerializeToString
        )
    server.add_generic_rpc_handlers(
        (grpc.method_handlers_generic_handler(SERVICE.full_name, table),)
    )
    address = f"127.0.0.1:{port}"
    if "tls" in mode:
        pair = (tls_file("server.key"), tls_file("server.crt"))
        server.add_secure_port(address, grpc.ssl_server_credentials([pair]))
    else:
        server.add_insecure_port(address)
    await server.start()
    stop = asyncio.Event()
    asyncio.get_running_loop().add_signal_handler(signal.SIGTERM, stop.set)
    await stop.wait()
    await server.stop(20)


# Client


def check(what, got, want):
    if got != want:
        raise AssertionError(f"{what}: got {got}, want {want}")


async def want(call, code):
    try:
        await call
    except grpc.aio.AioRpcError as error:
        if error.code() != code:
            raise AssertionError(f"want {code}, got {error!r}") from None
    else:
        raise AssertionError(f"want {code}, got a reply")


async def gather(calls):
    calls = list(calls)
    results = await asyncio.gather(*calls, return_exceptions=True)
    failed = [r for r in results if isinstance(r, BaseException)]
    if failed:
        raise AssertionError(f"{len(failed)} of {len(calls)} failed, such as: {failed[0]!r}")


class Peer:
    def __init__(self, channel, scale):
        self.scale = scale
        for name, (shape, request, reply) in METHODS.items():
            stub = getattr(channel, shape)(
                f"/{SERVICE.full_name}/{name}", request.SerializeToString, reply.FromString
            )
            setattr(self, name, stub)

    async def unary(self, up, down, **options):
        request = Simple(response_size=down)
        request.payload.body = bytes(up)
        reply = await self.UnaryCall(request, **options)
        check("reply", len(reply.payload.body), down)

    async def upload(self, count, size):
        async def messages():
            for _ in range(count):
                yield upload(size)

        reply = await self.StreamingInputCall(messages())
        check("uploaded", reply.aggregated_payload_size, count * size)

    async def drain(self, stream, count, size, each=None):
        got = 0
        async for message in stream:
            check("message", len(message.payload.body), size)
            got += 1
            if each:
                await each()
        check("messages", got, count)

    async def download(self, count, size, pause=0.0):
        each = (lambda: asyncio.sleep(pause)) if pause else None
        await self.drain(self.StreamingOutputCall(plan(count, size)), count, size, each)

    async def duplex(self, count, size, lockstep):
        turns = asyncio.Queue()

        async def messages():
            for _ in range(count):
                yield plan(1, size, up=size)
                if lockstep:
                    await turns.get()

        await self.drain(
            self.FullDuplexCall(messages()), count, size, lambda: turns.put(None)
        )

    async def run(self, case):
        scale = self.scale
        if case == "sizes":
            for size in SIZES:
                for name, call in {
                    "unary": lambda: self.unary(size, size),
                    "upload": lambda: self.upload(3, size),
                    "download": lambda: self.download(3, size),
                    "lockstep": lambda: self.duplex(3, size, True),
                    "duplex": lambda: self.duplex(3, size, False),
                }.items():
                    try:
                        await call()
                    except Exception as error:
                        raise AssertionError(f"{name} {size}: {error!r}") from None
        elif case == "many_unary":
            await gather(self.unary(100, 1000) for _ in range(1000 * scale))
        elif case == "many_large":
            await gather(self.unary(SIZES[i % 6], SIZES[(i + 3) % 6]) for i in range(60 * scale))
        elif case == "many_streams":
            calls = [
                lambda _: self.upload(20, 10_000),
                lambda _: self.download(20, 10_000),
                lambda i: self.duplex(20, 10_000, i % 2 == 0),
            ]
            await gather(calls[i % 3](i) for i in range(100 * scale))
        elif case == "long_download":
            await self.download(5000 * scale, 1000)
        elif case == "long_upload":
            await self.upload(5000 * scale, 1000)
        elif case == "long_duplex":
            await self.duplex(2000 * scale, 2000, False)
        elif case == "bulk_download":
            await self.download(100 * scale, 1 << 20)
        elif case == "bulk_upload":
            await self.upload(100 * scale, 1 << 20)
        elif case == "bulk_duplex":
            await self.duplex(200 * scale, 64 << 10, False)
        elif case == "slow_reader":

            async def others():
                for _ in range(50):
                    await self.unary(1000, 20_000)
                    await asyncio.sleep(0.01)

            await gather([*(self.download(60, 60_000, 0.02) for _ in range(4)), others()])
        elif case == "slow_tail":
            await self.download(60, 1000, 0.04)
            await self.download(40, 50_000, 0.04)
        elif case == "idle":
            for _ in range(4):
                await self.unary(100, 100_000)
                await asyncio.sleep(0.7)
        elif case == "steady":
            until = time.monotonic() + 2 * scale

            async def loop(i):
                while time.monotonic() < until:
                    await (self.unary(100, 10_000) if i % 4 else self.duplex(5, 5000, True))

            await gather(loop(i) for i in range(32))
        elif case == "drain":

            async def ready():
                await asyncio.sleep(0.3)
                print("READY", flush=True)

            streams = (
                self.drain(self.StreamingOutputCall(plan(50, 5000, 0.02)), 50, 5000)
                for _ in range(20)
            )
            await gather([*streams, ready()])
        else:
            await getattr(self, case)()

    async def send_all(self, call, messages, code):
        """The status of `call`, which may end before `messages` do.

        A write that meets the end of its call makes grpcio report INTERNAL,
        against any server. That says nothing about the peer, so it counts as
        `code`.
        """
        try:
            async for message in messages:
                await call.write(message)
            await call.done_writing()
        except (grpc.aio.AioRpcError, grpc.aio.UsageError, asyncio.InvalidStateError):
            pass
        except Exception as error:  # An internal class of grpcio.
            if "execute_batch" not in str(error):
                raise
        if await call.details() != "Internal error from Core":
            check("status", await call.code(), code)

    async def over_limit(self):
        await want(self.unary(LIMIT + 1, 0), Code.RESOURCE_EXHAUSTED)
        await want(self.unary(0, LIMIT), Code.RESOURCE_EXHAUSTED)

        async def messages():
            yield upload(LIMIT + 1)
            for _ in range(100):
                yield upload(100_000)

        for _ in range(5):
            await self.send_all(self.StreamingInputCall(), messages(), Code.RESOURCE_EXHAUSTED)
        await want(self.download(3, LIMIT), Code.RESOURCE_EXHAUSTED)
        await self.unary(1, 1)

    async def stalled_reader(self):
        held = [self.StreamingOutputCall(plan(200, 10_000)) for _ in range(3)]
        await asyncio.sleep(0.2)
        for _ in range(20):
            await self.unary(1000, 1000, timeout=5)
        for stream in held:
            await self.drain(stream, 200, 10_000)

    async def cancel(self):
        async def one(i, round):
            if i % 2 == 0:
                call = asyncio.ensure_future(self.unary(100, 100_000))
                await asyncio.sleep(i * 40e-6 * round)
                call.cancel()
                await asyncio.wait([call])
                return
            call = self.FullDuplexCall()
            await call.write(plan(50, 10_000))
            await call.read()
            call.cancel()
            check("status", await call.code(), Code.CANCELLED)

        for round in range(3 * self.scale):
            await gather(one(i, round) for i in range(100))
            await self.unary(1, 1)

    async def deadline(self):
        async def one(i):
            request = plan(2, 1000, 0.6)
            call = self.StreamingOutputCall(request, timeout=(1 + i % 100) / 1000)
            await want(call.read(), Code.DEADLINE_EXCEEDED)

        await gather(one(i) for i in range(200))
        await self.unary(1, 1)

    async def early_status(self):
        async def one():
            async def messages():
                yield plan(1, 1000, up=1000)
                last = Out()
                last.response_status.code = Code.FAILED_PRECONDITION.value[0]
                last.response_status.message = "stop"
                yield last
                for _ in range(1000):
                    yield plan(0, 0, up=20_000)

            call = self.FullDuplexCall()
            sending = asyncio.ensure_future(
                self.send_all(call, messages(), Code.FAILED_PRECONDITION)
            )
            check("first", len((await call.read()).payload.body), 1000)
            await sending

        await gather(one() for _ in range(50))
        call = self.FullDuplexCall()
        await call.done_writing()
        check("status", await call.code(), Code.OK)
        await self.unary(1, 1)

    async def metadata(self):
        for size in [0, 1, 1000, 6000]:
            text, binary = "v" * size, b"\xfe" * (size // 8)
            call = self.UnaryCall(
                Simple(response_size=10), metadata=((INITIAL, text), (TRAILING, binary))
            )
            await call
            check("initial", dict(await call.initial_metadata()).get(INITIAL), text)
            check("trailing", dict(await call.trailing_metadata()).get(TRAILING), binary)
        try:
            await self.UnaryCall(Simple(), metadata=((INITIAL, "v" * 30_000),))
            print("  huge metadata: OK")
        except grpc.aio.AioRpcError as error:
            print("  huge metadata:", error.code(), error.details())
        text = "\t\ntest with whitespace\r\nand Unicode BMP \u263a and non-BMP \U0001f608\t\n"
        for message in [text, text * 20]:
            request = Simple()
            request.response_status.code = Code.ABORTED.value[0]
            request.response_status.message = message
            try:
                await self.UnaryCall(request)
            except grpc.aio.AioRpcError as error:
                check("status", (error.code(), error.details()), (Code.ABORTED, message))
        await self.unary(1, 1)


async def call(port, mode, cases):
    options = [("grpc.enable_retries", 1)]
    if "ping" in mode:
        options += [
            ("grpc.keepalive_time_ms", int(mode["ping"])),
            ("grpc.keepalive_permit_without_calls", 1),
        ]
    if "nobdp" in mode:
        options.append(("grpc.http2.bdp_probe", 0))
    compression = grpc.Compression.Gzip if "gzip" in mode else None
    address = f"127.0.0.1:{port}"
    if "tls" in mode:
        options.append(("grpc.ssl_target_name_override", "localhost"))
        channel = grpc.aio.secure_channel(
            address, grpc.ssl_channel_credentials(tls_file("ca.crt")), options, compression
        )
    else:
        channel = grpc.aio.insecure_channel(address, options, compression)
    passed = True
    async with channel:
        peer = Peer(channel, int(mode.get("scale", 1)))
        for case in cases.split(","):
            start = time.monotonic()
            try:
                await asyncio.wait_for(peer.run(case), int(mode.get("limit", 60)))
                error = None
            except TimeoutError:
                error = "HANG"
            except Exception as failure:
                error = repr(failure)
            took = int((time.monotonic() - start) * 1000)
            print(f"FAIL {case} {took} ms: {error}" if error else f"ok {case} {took} ms", flush=True)
            passed = passed and not error
    return passed


def main():
    command, port, mode = sys.argv[1], sys.argv[2], parse(sys.argv[3])
    if command == "serve":
        asyncio.run(serve(port, mode))
    elif not asyncio.run(call(port, mode, sys.argv[4])):
        sys.exit(1)


if __name__ == "__main__":
    main()
