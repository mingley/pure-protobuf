"""Create a fixture-only Linux loopback request observer from RX-10k."""
from pathlib import Path
import sys


def generate():
    source = Path("docs/evidence/rx-10k/socket.c").read_text()
    def between(a, b, replacement):
        nonlocal source
        assert source.count(a) == 1
        i = source.index(a)
        j = source.index(b, i)
        source = source[:i] + replacement + source[j:]

    between("// Private RX-10k", "#define _GNU_SOURCE", """// RX-10p client. One exact loopback Prost workload only. No payload storage.
""")
    between("__attribute__((constructor))", "    char *end;", r"""static uint16_t fixture_port;
__attribute__((constructor)) static void init(int argc, char **argv) {
    const char *arg = getenv("RX10P_TRACE_FD");
    if (!arg) return;
    const char *fixed[] = {
        "load", "--transport=native", "--codec=prost", "--shape=server_stream",
        "--req-bytes=1024", "--resp-bytes=1024", "--stream-msgs=4", "--connections=1",
        "--max-in-flight=8", "--duration-secs=15", "--compression=identity", "--output=metrics.json"
    };
    if (argc != 16) _exit(110);
    for (size_t i = 0; i < sizeof fixed / sizeof *fixed; i++)
        if (strcmp(argv[i + 1], fixed[i])) _exit(110);
    const char *count = getenv("RX_CLIENT_COUNT");
    const char address[] = "--server_addr=127.0.0.1:";
    const char prefix[] = "--rpc-count=";
    if (!count || !getenv("RX_CLIENT_TRACE") || strncmp(argv[13], prefix, sizeof prefix - 1)
        || strcmp(count, argv[13] + sizeof prefix - 1)
        || (strcmp(count, "128") && strcmp(count, "2048"))
        || strcmp(argv[14], "--first-response-latency")
        || strncmp(argv[15], address, sizeof address - 1)) _exit(110);
    char *tail;
    long port = strtol(argv[15] + sizeof address - 1, &tail, 10);
    if (*tail || port < 1024 || port > 65535) _exit(110);
    fixture_port = htons((uint16_t)port);
""")
    between("int accept4(", "// The fixture never", """int connect(int fd, const struct sockaddr *addr, socklen_t len) {
    if (!trace) return syscall(SYS_connect, fd, addr, len);
    struct sockaddr_in peer, local;
    if (atomic_load(&tracked) != -1 || !addr || len != sizeof peer) _exit(113);
    memcpy(&peer, addr, len);
    if (peer.sin_family != AF_INET || peer.sin_addr.s_addr != htonl(INADDR_LOOPBACK) ||
        peer.sin_port != fixture_port) _exit(113);
    int rc = syscall(SYS_connect, fd, addr, len);
    int saved = errno;
    socklen_t n = sizeof local;
    if ((rc && saved != EINPROGRESS) || getsockname(fd, (struct sockaddr *)&local, &n) ||
        local.sin_family != AF_INET || local.sin_addr.s_addr != htonl(INADDR_LOOPBACK)) _exit(113);
    cookie = socket_cookie(fd);
    trace->accepts = 1;
    atomic_store(&tracked, fd);
    errno = saved;
    return rc;
}

""")
    between("static void consume(", "    while (n)", r"""static size_t preface_seen;
static void consume(const uint8_t *buf, size_t n, size_t *pos) {
    static const char preface[] = "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
    if (preface_seen < sizeof preface - 1) {
        size_t take = sizeof preface - 1 - preface_seen;
        if (take > n) take = n;
        if (memcmp(preface + preface_seen, buf, take)) _exit(118);
        buf += take;
        n -= take;
        preface_seen += take;
        if (preface_seen < sizeof preface - 1) return;
        // Synthetic frame: 9 + 15 bytes. Keep actual syscall byte counts intact.
        struct frame p = {.kind = 255, .length = 15};
        if (capacity - *pos < sizeof p) _exit(116);
        memcpy((uint8_t *)trace + *pos, &p, sizeof p);
        *pos += sizeof p;
    }
""")
    return source


if __name__ == "__main__":
    with Path(sys.argv[1]).open("x") as out:
        out.write(generate())
