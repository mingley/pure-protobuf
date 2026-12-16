"""Switch the RX-10p loopback client observer from socket writes to reads."""
from pathlib import Path
import sys

sys.path.insert(0, "docs/evidence/rx-10p")
import probe


def generate():
    # Keep the fixture guards and reader-independent record layout. The peer
    # sends SETTINGS first, so skip the client's connection preface handling.
    text = probe.generate().replace("RX10P_TRACE_FD", "RX10T_TRACE_FD")
    text = text.replace("RX-10p client", "RX-10t response reader")
    start = text.index("static size_t preface_seen;")
    end = text.index("// Linux x86-64 socket output imports")
    reader = text.index("    while (n)", start)
    text = text[:start] + """static void consume(const uint8_t *buf, size_t n, size_t *pos) {
""" + text[reader:end]
    return text.replace("writing", "reading").replace("writers", "readers") + """
// All three input functions imported by this build. Count consumed bytes
// once. Fail on peeking, truncation and other unanticipated input flags.
ssize_t read(int fd, void *buf, size_t n) {
    uint64_t start = begin(fd);
    ssize_t rc = syscall(SYS_read, fd, buf, n);
    return start ? finish(start, rc, 1, &(struct iovec){buf, n}, 1) : rc;
}
ssize_t recv(int fd, void *buf, size_t n, int flags) {
    uint64_t start = begin(fd);
    if (start && (flags & ~MSG_DONTWAIT)) _exit(118);
    ssize_t rc = syscall(SYS_recvfrom, fd, buf, n, flags, NULL, NULL);
    return start ? finish(start, rc, 2, &(struct iovec){buf, n}, 1) : rc;
}
ssize_t recvmsg(int fd, struct msghdr *msg, int flags) {
    uint64_t start = begin(fd);
    if (start && (flags & ~MSG_DONTWAIT)) _exit(118);
    ssize_t rc = syscall(SYS_recvmsg, fd, msg, flags);
    return start ? finish(start, rc, 3, msg->msg_iov, msg->msg_iovlen) : rc;
}
"""


if __name__ == "__main__":
    with Path(sys.argv[1]).open("x") as out:
        out.write(generate())
