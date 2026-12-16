// Test the observer on anonymous Unix sockets. No TCP connection or accept.
#include "socket.c"
#include <assert.h>

int main(void) {
    assert(trace && !trace->calls && !trace->accepts);
    int s[2], size = 4096;
    assert(!socketpair(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK, 0, s));
    assert(!setsockopt(s[0], SOL_SOCKET, SO_SNDBUF, &size, sizeof size));
    cookie = socket_cookie(s[0]);
    trace->accepts = 1;
    atomic_store(&tracked, s[0]);
    static const uint8_t stream[] = {
        0,0,0,4,0,0,0,0,0,
        0,0,16,0,0,0,0,0,1,
        'c','o','n','t','i','n','u','a','t','i','o','n','t','e','s','t',
        0,0,0,1,5,0,0,0,1,
        0,0,0,1,4,0,0,0,3,
    };
    uint8_t *b = (uint8_t *)stream;
    assert(write(s[0], b, 3) == 3 && trace->unfinished == 3);
    const struct iovec vec[] = {{b+3, 2}, {NULL, 0}, {b+5, 17}};
    assert(writev(s[0], vec, 3) == 19 && trace->unfinished == 13);
    assert(send(s[0], b+22, 8, 0) == 8 && trace->unfinished == 21);
    struct iovec end[] = {{b+30, 3}, {b+33, sizeof stream - 33}};
    struct msghdr msg = {.msg_iov = end, .msg_iovlen = 2};
    assert(sendmsg(s[0], &msg, 0) == (ssize_t)sizeof stream-30);
    assert(trace->frames == 4 && trace->unfinished == 0);
    assert(sendto(s[0], b, 0, 0, NULL, 0) == 0);
    uint8_t sink[65536];
    assert(read(s[1], sink, sizeof sink) == (ssize_t)sizeof stream);

    static const uint8_t large[65536] = {0,0xff,0xf7,0,0,0,0,0,3};
    ssize_t wrote = send(s[0], large, sizeof large, 0);
    assert(wrote > 0 && wrote < (ssize_t)sizeof large);
    assert(trace->unfinished == (uint32_t)wrote);
    assert(send(s[0], large+wrote, sizeof large-wrote, 0) == -1 && errno == EAGAIN);
    assert(trace->unfinished == (uint32_t)wrote);
    while (wrote < (ssize_t)sizeof large) {
        assert(read(s[1], sink, sizeof sink) > 0);
        ssize_t n = send(s[0], large+wrote, sizeof large-wrote, 0);
        assert(n > 0);
        wrote += n;
    }
    assert(trace->frames == 5 && trace->unfinished == 0);
    assert(read(s[1], sink, sizeof sink) > 0);
    assert(!close(s[1]));
    assert(send(s[0], b, 3, MSG_NOSIGNAL) == -1 && errno == EPIPE);
    assert(!close(s[0]) && atomic_load(&tracked) == -2);
    return 0;
}
