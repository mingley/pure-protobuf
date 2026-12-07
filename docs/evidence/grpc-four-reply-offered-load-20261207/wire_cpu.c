#define _GNU_SOURCE
#include <arpa/inet.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdatomic.h>
#include <sys/mman.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <time.h>
#include <unistd.h>

/* Diagnostic-only Linux receiver, attached to the client during separate CPU runs. */
struct mark { unsigned completed; uint64_t wall, client, server, allocs, bytes; };
static struct mark marks[1024];
static size_t mark_count, header_used, remaining;
static unsigned completed, warmup, expected, connections;
static int peer_port, selected = -1, terminal;
static clockid_t server_clock;
static const _Atomic uint64_t *allocations;
static const char *path;
static unsigned char header[9];
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static uint64_t nanos(clockid_t id) {
    struct timespec time;
    if (clock_gettime(id, &time)) _exit(121);
    return (uint64_t)time.tv_sec * 1000000000 + (uint64_t)time.tv_nsec;
}
__attribute__((constructor)) static void init(void) {
    path = getenv("RPC_WINDOW_FILE");
    if (!path) return;
    const char *counters=getenv("RPC_WINDOW_ALLOCS");
    if (counters) {
        int fd=open(counters,O_RDONLY);
        if (fd<0) _exit(123);
        allocations=mmap(NULL,16,PROT_READ,MAP_SHARED,fd,0);
        if (allocations==MAP_FAILED) _exit(123);
        close(fd);
    }
    peer_port = atoi(getenv("RPC_WINDOW_PORT"));
    warmup = (unsigned)atoi(getenv("RPC_WINDOW_WARMUP"));
    expected = (unsigned)atoi(getenv("RPC_WINDOW_OFFERED"));
    if (clock_getcpuclockid(atoi(getenv("RPC_WINDOW_SERVER_PID")), &server_clock)) _exit(120);
}
static void finish_frame(void) {
    if (terminal) {
        completed++;
        if (completed == warmup || (completed > warmup &&
             ((completed - warmup) % 128 == 0 || completed - warmup == expected))) {
            if (mark_count == sizeof marks / sizeof marks[0]) _exit(122);
            marks[mark_count++] = (struct mark){completed, nanos(CLOCK_MONOTONIC_RAW),
                nanos(CLOCK_PROCESS_CPUTIME_ID), nanos(server_clock),
                allocations ? atomic_load_explicit(allocations,memory_order_relaxed) : 0,
                allocations ? atomic_load_explicit(allocations+1,memory_order_relaxed) : 0};
        }
    }
    header_used = 0;
}
static void consume(const unsigned char *data, size_t length) {
    while (length != 0) {
        if (header_used < sizeof header) {
            size_t take = sizeof header - header_used;
            if (take > length) take = length;
            memcpy(header + header_used, data, take);
            header_used += take; data += take; length -= take;
            if (header_used != sizeof header) continue;
            remaining = ((size_t)header[0] << 16) | ((size_t)header[1] << 8) | header[2];
            terminal = header[3] == 1 && (header[4] & 1) &&
                ((header[5] & 127) || header[6] || header[7] || header[8]);
            if (remaining == 0) finish_frame();
        } else {
            size_t take = remaining < length ? remaining : length;
            data += take; remaining -= take; length -= take;
            if (!remaining) finish_frame();
        }
    }
}
static void observe(int fd, const struct iovec *iov, size_t count, ssize_t result) {
    if (result <= 0 || !path) return;
    pthread_mutex_lock(&lock);
    if (selected < 0) {
        struct sockaddr_in addr;
        socklen_t len=sizeof addr;
        if (getpeername(fd,(struct sockaddr *)&addr,&len) == 0 && addr.sin_family == AF_INET
                && ntohs(addr.sin_port) == peer_port) { selected=fd; connections++; }
    }
    if (selected == fd) {
        size_t left=(size_t)result;
        for (size_t i=0;i<count && left;i++) {
            size_t n=iov[i].iov_len < left ? iov[i].iov_len : left;
            consume(iov[i].iov_base,n);left-=n;
        }
    }
    pthread_mutex_unlock(&lock);
}
ssize_t recv(int fd, void *buf, size_t n, int flags) {
    ssize_t rc=syscall(SYS_recvfrom,fd,buf,n,flags,NULL,NULL);
    struct iovec iov={buf,n}; if (!(flags & MSG_PEEK)) observe(fd,&iov,1,rc); return rc;
}
ssize_t recvfrom(int fd, void *buf, size_t n, int flags, struct sockaddr *addr, socklen_t *len) {
    ssize_t rc=syscall(SYS_recvfrom,fd,buf,n,flags,addr,len);
    struct iovec iov={buf,n}; if (!(flags & MSG_PEEK)) observe(fd,&iov,1,rc); return rc;
}
ssize_t recvmsg(int fd, struct msghdr *msg, int flags) {
    ssize_t rc=syscall(SYS_recvmsg,fd,msg,flags);
    if (rc>0 && !(flags & MSG_PEEK)) observe(fd,msg->msg_iov,msg->msg_iovlen,rc);
    return rc;
}
ssize_t read(int fd,void *buf,size_t n) {
    ssize_t rc=syscall(SYS_read,fd,buf,n);
    struct iovec iov={buf,n}; observe(fd,&iov,1,rc); return rc;
}
ssize_t readv(int fd,const struct iovec *iov,int count) {
    ssize_t rc=syscall(SYS_readv,fd,iov,count);
    observe(fd,iov,(size_t)count,rc); return rc;
}
__attribute__((destructor)) static void report(void) {
    if (!path) return;
    FILE *f=fopen(path,"w"); if (!f) return;
    fprintf(f,"%u %u\n",connections,completed);
    for (size_t i=0;i<mark_count;i++)
        fprintf(f,"%u %llu %llu %llu %llu %llu\n",marks[i].completed,
                (unsigned long long)marks[i].wall,(unsigned long long)marks[i].client,
                (unsigned long long)marks[i].server, (unsigned long long)marks[i].allocs,
                (unsigned long long)marks[i].bytes);
    fclose(f);
}
