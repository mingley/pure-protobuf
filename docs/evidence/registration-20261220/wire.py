"""Independent loopback SETTINGS checks using the native interop server."""
from contextlib import contextmanager
import hashlib
from pathlib import Path
import runpy
import socket
import ssl
import struct
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "scripts"))
helpers = runpy.run_path(str(ROOT / "scripts/grpc-http2-upstream-server-interop.py"))
CERTS = ROOT / "pbrs-grpc/tests/tls_data"


@contextmanager
def server(binary, tls):
    port = helpers["free_port"]()
    cmd = [binary, "--port", str(port)]
    if tls:
        cmd += ["--use_tls=true", "--tls_cert_file", CERTS / "server.crt",
                "--tls_key_file", CERTS / "server.key"]
    with subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as child:
        try:
            helpers["wait_for_server"](child, port)
            yield ("127.0.0.1", port)
            assert child.poll() is None
        finally:
            child.terminate()
            child.wait(timeout=5)


def read_exact(conn, length):
    data = bytearray()
    while len(data) < length:
        piece = conn.recv(length - len(data))
        if not piece:
            raise EOFError("truncated frame")
        data.extend(piece)
    return data


def check(conn, size):
    preface = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"
    conn.sendall(preface + struct.pack("!3sBBIHI", b"\0\0\x06", 4, 0, 0, 5, size))
    frames = []
    for _ in range(8):
        raw, kind, flags, stream = struct.unpack("!3sBBI", read_exact(conn, 9))
        length = int.from_bytes(raw, "big")
        assert length <= 16384 and stream == 0
        body = read_exact(conn, length)
        if not frames:
            assert kind == 4 and flags == 0 and length % 6 == 0
            frames.append("SETTINGS")
        elif kind == 8:
            assert length == 4
            frames.append("WINDOW_UPDATE")
        elif size == 16384:
            assert (kind, flags, length) == (4, 1, 0)
            return frames + ["ACK"]
        else:
            assert kind == 7 and flags == 0 and length >= 8
            assert struct.unpack_from("!II", body) == (0, 1)
            assert conn.recv(1) == b""
            return frames + ["GOAWAY(last=0,PROTOCOL_ERROR)", "EOF"]
    raise AssertionError(frames)


def main(binary):
    print("SHA-256", hashlib.sha256(binary.read_bytes()).hexdigest())
    with server(binary, False) as addr:
        for size in (16383, 16384):
            with socket.create_connection(addr, timeout=3) as raw:
                print("plaintext", size, *check(raw, size))
    with server(binary, True) as addr:
        for version in (ssl.TLSVersion.TLSv1_2, ssl.TLSVersion.TLSv1_3):
            ctx = ssl.create_default_context(cafile=str(CERTS / "ca.crt"))
            ctx.minimum_version = ctx.maximum_version = version
            ctx.set_alpn_protocols(["h2"])
            for size in (16383, 16384):
                with socket.create_connection(addr, timeout=3) as raw:
                    with ctx.wrap_socket(raw, server_hostname="localhost") as tls:
                        assert tls.selected_alpn_protocol() == "h2"
                        print(tls.version(), tls.cipher()[0], size, *check(tls, size))
            ctx.set_alpn_protocols(["h2c"])
            with socket.create_connection(addr, timeout=3) as raw:
                try:
                    with ctx.wrap_socket(raw, server_hostname="localhost"):
                        raise AssertionError("unexpected h2c handshake")
                except ssl.SSLError as error:
                    # Some Python/OpenSSL pairs expose the alert as text only.
                    assert (error.reason == "TLSV1_ALERT_NO_APPLICATION_PROTOCOL" or
                            "tlsv1 alert no application protocol" in str(error).lower()), error
                    print(version.name, "h2c", "no_application_protocol")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    main(Path(sys.argv[1]).resolve())
