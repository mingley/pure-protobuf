// Local diagnostic for one loopback plaintext rpc-bench load-server.
// Record HTTP/2 frame headers and syscall completion times. Skip all bodies.
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

struct record {
    uint64_t ns;
    uint32_t stream, length, batch;
    uint8_t kind, flags, output, thread;
};
struct trace {
    uint32_t used, accepts, reads, writes;
    struct record events[];
};
static struct trace *trace;
static size_t max_events;
static _Atomic int tracked = -1;
static _Thread_local unsigned thread;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static unsigned threads;
static const char preface[] = "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
static size_t skipped;

__attribute__((constructor)) static void init(void) {
    const char *arg = getenv("RX10_TRACE_FD");
    if (!arg) return;
    int fd = atoi(arg);
    struct stat stat;
    if (fd < 3 || fstat(fd, &stat) || stat.st_size < (off_t)sizeof *trace) _exit(111);
    trace = mmap(NULL, (size_t)stat.st_size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (trace == MAP_FAILED) _exit(112);
    max_events = ((size_t)stat.st_size - sizeof *trace) / sizeof(struct record);
}

int accept4(int fd, struct sockaddr *addr, socklen_t *len, int flags) {
    int rc = syscall(SYS_accept4, fd, addr, len, flags);
    if (trace && rc >= 0) {
        struct sockaddr_in peer;
        socklen_t n = sizeof peer;
        if (getpeername(rc, (struct sockaddr *)&peer, &n) || peer.sin_family != AF_INET ||
            peer.sin_addr.s_addr != htonl(INADDR_LOOPBACK) || trace->accepts++) _exit(113);
        atomic_store(&tracked, rc);
    }
    return rc;
}

struct decoder {
    uint8_t header[9];
    size_t have;
    uint32_t remaining;
};
static struct decoder direction[2];
static void consume(const uint8_t *buf, size_t size, struct record mark) {
    struct decoder *d = &direction[mark.output];
    if (!mark.output && skipped < sizeof preface - 1) {
        size_t take = sizeof preface - 1 - skipped;
        if (take > size) take = size;
        if (memcmp(preface + skipped, buf, take)) _exit(114);
        skipped += take; size -= take; buf += take;
    }
    while (size) {
        if (d->have < 9) {
            size_t n = 9 - d->have;
            if (n > size) n = size;
            memcpy(d->header + d->have, buf, n);
            d->have += n; buf += n; size -= n;
            if (d->have < 9) return;
            d->remaining = d->header[0] << 16 | d->header[1] << 8 | d->header[2];
        }
        size_t n = d->remaining < size ? d->remaining : size;
        d->remaining -= n; buf += n; size -= n;
        if (d->remaining) return;
        const uint8_t *h = d->header;
        mark.length = h[0] << 16 | h[1] << 8 | h[2];
        mark.kind = h[3];
        mark.flags = h[4];
        mark.stream = (h[5] & 127) << 24 | h[6] << 16 | h[7] << 8 | h[8];
        if (trace->used >= max_events) _exit(115);
        trace->events[trace->used++] = mark;
        d->have = 0;
    }
}

static void observe(int fd, int output, const struct iovec *iov, size_t count, ssize_t rc) {
    if (rc <= 0 || fd != atomic_load(&tracked)) return;
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC_RAW, &now)) _exit(116);
    // Each connection has one HTTP/2 driver. The lock also serializes the
    // parsers when ownership migrates between Tokio workers.
    pthread_mutex_lock(&lock);
    if (!thread) thread = ++threads;
    if (thread > UINT8_MAX) _exit(117);
    struct record mark = {
        .ns = (uint64_t)now.tv_sec * 1000000000 + now.tv_nsec,
        .batch = output ? ++trace->writes : ++trace->reads,
        .output = output,
        .thread = thread
    };
    size_t left = (size_t)rc;
    for (size_t i = 0; i < count && left; i++) {
        size_t n = iov[i].iov_len < left ? iov[i].iov_len : left;
        consume(iov[i].iov_base, n, mark);
        left -= n;
    }
    if (left) _exit(118);
    pthread_mutex_unlock(&lock);
}

// Cover the socket IO imports in the pinned Linux x86-64 binary.
ssize_t read(int fd, void *b, size_t n) {
    ssize_t rc = syscall(SYS_read, fd, b, n);
    observe(fd, 0, &(struct iovec){b,n}, 1, rc);
    return rc;
}
ssize_t write(int fd, const void *b, size_t n) {
    ssize_t rc = syscall(SYS_write, fd, b, n);
    observe(fd, 1, &(struct iovec){(void *)b,n}, 1, rc);
    return rc;
}
ssize_t writev(int fd, const struct iovec *iov, int n) {
    ssize_t rc = syscall(SYS_writev, fd, iov, n);
    observe(fd, 1, iov, n, rc);
    return rc;
}
ssize_t recv(int fd, void *b, size_t n, int flags) {
    ssize_t rc = syscall(SYS_recvfrom, fd, b, n, flags, NULL, NULL);
    if (!(flags & MSG_PEEK)) observe(fd, 0, &(struct iovec){b,n}, 1, rc);
    return rc;
}
ssize_t send(int fd, const void *b, size_t n, int flags) {
    ssize_t rc = syscall(SYS_sendto, fd, b, n, flags, NULL, 0);
    observe(fd, 1, &(struct iovec){(void *)b,n}, 1, rc);
    return rc;
}
ssize_t recvmsg(int fd, struct msghdr *m, int flags) {
    ssize_t rc = syscall(SYS_recvmsg, fd, m, flags);
    if (rc > 0 && !(flags & MSG_PEEK)) observe(fd, 0, m->msg_iov, m->msg_iovlen, rc);
    return rc;
}
ssize_t sendmsg(int fd, const struct msghdr *m, int flags) {
    ssize_t rc = syscall(SYS_sendmsg, fd, m, flags);
    if (rc > 0) observe(fd, 1, m->msg_iov, m->msg_iovlen, rc);
    return rc;
}
