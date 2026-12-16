// Private RX-10k load-server probe. Linux x86-64, one loopback connection.
// No payloads. Each call record is followed by the HTTP/2 frames it FINISHED.
// Intersect cumulative 9+length intervals with [offset, offset+max(rc,0))
// to recover split headers, partial bodies and writes spanning several RPCs.
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <limits.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <time.h>
#include <unistd.h>

struct trace {
    uint64_t used, bytes;
    uint32_t accepts, calls, frames, unfinished;
};
struct call {
    uint64_t start, end, offset, attempted;
    int64_t result;
    uint32_t tid, error, method, frames;
};
struct frame {
    uint32_t stream, length;
    uint8_t kind, flags, padding[2];
};
_Static_assert(__BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__ && sizeof(struct trace) == 32 &&
               sizeof(struct call) == 56 && sizeof(struct frame) == 12, "trace layout");
static struct trace *trace;
static size_t capacity;
static _Atomic int tracked = -1;
static atomic_flag writing = ATOMIC_FLAG_INIT;
static uint64_t cookie;
static _Thread_local uint32_t tid;

__attribute__((constructor)) static void init(int argc, char **argv) {
    const char *arg = getenv("RX10K_TRACE_FD");
    if (!arg) return;
    if (argc < 6 || strcmp(argv[1], "load-server")) _exit(110);
    unsigned fixture = 0;
    for (int i = 2; i < argc; ++i) {
        if (!strcmp(argv[i], "--port=0")) fixture |= 1;
        else if (!strcmp(argv[i], "--transport=native")) fixture |= 2;
        else if (!strcmp(argv[i], "--codec=prost")) fixture |= 4;
        else if (!strcmp(argv[i], "--compression=identity")) fixture |= 8;
        else if (strcmp(argv[i], "--response-channel-depth=1") &&
                 strcmp(argv[i], "--response-channel-depth=8")) _exit(110);
    }
    if (fixture != 15) _exit(110);
    char *end;
    long fd = strtol(arg, &end, 10);
    struct stat st;
    if (*end || fd < 3 || fd > INT_MAX || fstat((int)fd, &st) ||
        !S_ISREG(st.st_mode) || st.st_nlink || st.st_uid != geteuid() ||
        st.st_size < (off_t)(sizeof *trace + sizeof(struct call))) _exit(111);
    capacity = (size_t)st.st_size;
    trace = mmap(NULL, capacity, PROT_READ | PROT_WRITE, MAP_SHARED, (int)fd, 0);
    if (trace == MAP_FAILED || trace->used) _exit(112);
    *trace = (struct trace){.used = sizeof *trace};
}

static uint64_t socket_cookie(int fd) {
    uint64_t value;
    socklen_t n = sizeof value;
    if (getsockopt(fd, SOL_SOCKET, SO_COOKIE, &value, &n) || n != sizeof value) _exit(113);
    return value;
}

int accept4(int fd, struct sockaddr *addr, socklen_t *len, int flags) {
    int rc = syscall(SYS_accept4, fd, addr, len, flags);
    if (trace && rc >= 0) {
        int saved = errno;
        struct sockaddr_in peer, local;
        socklen_t a = sizeof peer, b = sizeof local;
        if (atomic_load(&tracked) != -1 ||
            getpeername(rc, (struct sockaddr *)&peer, &a) ||
            getsockname(rc, (struct sockaddr *)&local, &b) ||
            peer.sin_family != AF_INET || local.sin_family != AF_INET ||
            peer.sin_addr.s_addr != htonl(INADDR_LOOPBACK) ||
            local.sin_addr.s_addr != htonl(INADDR_LOOPBACK)) _exit(113);
        cookie = socket_cookie(rc);
        trace->accepts = 1;
        atomic_store(&tracked, rc);
        errno = saved;
    }
    return rc;
}

// The fixture never duplicates descriptors. Stop before the fd can be reused.
int close(int fd) {
    if (fd >= 0 && fd == atomic_load(&tracked)) {
        int saved = errno;
        if (socket_cookie(fd) != cookie) _exit(113);
        atomic_store(&tracked, -2);
        errno = saved;
    }
    return syscall(SYS_close, fd);
}

static uint64_t now(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC_RAW, &t)) _exit(114);
    return (uint64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

static uint64_t begin(int fd) {
    if (fd < 0 || fd != atomic_load_explicit(&tracked, memory_order_acquire)) return 0;
    // One HTTP/2 driver at a time. Fail instead of serializing concurrent
    // writers, which would change their scheduling and obscure byte order.
    if (atomic_flag_test_and_set_explicit(&writing, memory_order_acquire)) _exit(115);
    if (!tid) tid = syscall(SYS_gettid);
    return now();
}

static uint8_t header[9];
static uint32_t have, left, length;

static void consume(const uint8_t *buf, size_t n, size_t *pos) {
    while (n) {
        if (have < sizeof header) {
            size_t take = sizeof header - have;
            if (take > n) take = n;
            memcpy(header + have, buf, take);
            have += take;
            buf += take;
            n -= take;
            if (have < sizeof header) return;
            left = length = header[0] << 16 | header[1] << 8 | header[2];
        }
        size_t take = n < left ? n : left;
        left -= take;
        n -= take;
        buf += take;
        if (left) return;
        struct frame f = {
            .stream = (header[5] & 127) << 24 | header[6] << 16 | header[7] << 8 | header[8],
            .length = length, .kind = header[3], .flags = header[4]
        };
        if (capacity - *pos < sizeof f) _exit(116);
        memcpy((uint8_t *)trace + *pos, &f, sizeof f);
        *pos += sizeof f;
        have = length = 0;
    }
}

static ssize_t finish(uint64_t start, ssize_t result, uint32_t method,
                      const struct iovec *iov, size_t count) {
    int saved = errno;
    uint64_t end = now();
    size_t pos = trace->used;
    if (capacity - pos < sizeof(struct call)) _exit(116);
    pos += sizeof(struct call);
    struct call c = {
        .start = start, .end = end, .offset = trace->bytes, .result = result,
        .tid = tid, .error = result < 0 ? (uint32_t)saved : 0, .method = method
    };
    if (count > IOV_MAX) _exit(117);
    size_t sent = result > 0 ? (size_t)result : 0;
    for (size_t i = 0; i < count; ++i) {
        size_t n = iov[i].iov_len;
        if (UINT64_MAX - c.attempted < n) _exit(117);
        c.attempted += n;
        if (n > sent) n = sent;
        if (n) consume(iov[i].iov_base, n, &pos);
        sent -= n;
    }
    if (sent) _exit(117);
    c.frames = (pos - trace->used - sizeof c) / sizeof(struct frame);
    // Odd frame counts put subsequent calls on a four-byte boundary.
    memcpy((uint8_t *)trace + trace->used, &c, sizeof c);
    if (result > 0) trace->bytes += result;
    trace->calls++;
    trace->frames += c.frames;
    trace->unfinished = have + length - left;
    trace->used = pos;
    atomic_flag_clear_explicit(&writing, memory_order_release);
    errno = saved;
    return result;
}

// Linux x86-64 socket output imports in the pinned benchmark.
ssize_t write(int fd, const void *buf, size_t n) {
    uint64_t start = begin(fd);
    ssize_t rc = syscall(SYS_write, fd, buf, n);
    return start ? finish(start, rc, 1, &(struct iovec){(void *)buf, n}, 1) : rc;
}
ssize_t writev(int fd, const struct iovec *iov, int n) {
    uint64_t start = begin(fd);
    ssize_t rc = syscall(SYS_writev, fd, iov, n);
    return start ? finish(start, rc, 2, iov, n) : rc;
}
ssize_t send(int fd, const void *buf, size_t n, int flags) {
    uint64_t start = begin(fd);
    ssize_t rc = syscall(SYS_sendto, fd, buf, n, flags, NULL, 0);
    return start ? finish(start, rc, 3, &(struct iovec){(void *)buf, n}, 1) : rc;
}
ssize_t sendmsg(int fd, const struct msghdr *msg, int flags) {
    uint64_t start = begin(fd);
    ssize_t rc = syscall(SYS_sendmsg, fd, msg, flags);
    return start ? finish(start, rc, 4, msg->msg_iov, msg->msg_iovlen) : rc;
}
ssize_t sendto(int fd, const void *buf, size_t n, int flags,
               const struct sockaddr *dest, socklen_t len) {
    uint64_t start = begin(fd);
    ssize_t rc = syscall(SYS_sendto, fd, buf, n, flags, dest, len);
    return start ? finish(start, rc, 5, &(struct iovec){(void *)buf, n}, 1) : rc;
}
