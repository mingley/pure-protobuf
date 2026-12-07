#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>
#include <unwind.h>

enum { DEPTH = 12, SLOTS = 65536 };
struct row { uint64_t size_op, ip[DEPTH]; };
struct records { _Atomic uint64_t used, armed; struct row rows[SLOTS]; };
static struct records *records;
static void *(*copy_impl)(void *, const void *, size_t);
static void *(*move_impl)(void *, const void *, size_t);
static _Thread_local int in_hook;

static void *bootstrap(void *dst, const void *src, size_t n) {
    volatile unsigned char *to = dst;
    const volatile unsigned char *from = src;
    if ((uintptr_t)dst <= (uintptr_t)src) {
        for (size_t i=0; i<n; i++) to[i]=from[i];
    } else {
        while (n) { --n; to[n]=from[n]; }
    }
    return dst;
}
struct cursor { struct row *row; unsigned depth; };
static _Unwind_Reason_Code collect(struct _Unwind_Context *ctx, void *arg) {
    struct cursor *c = arg;
    if (c->depth == DEPTH) return _URC_END_OF_STACK;
    c->row->ip[c->depth++] = _Unwind_GetIP(ctx);
    return _URC_NO_REASON;
}
__attribute__((constructor))
static void start(void) {
    copy_impl = dlsym(RTLD_NEXT,"memcpy");
    move_impl = dlsym(RTLD_NEXT,"memmove");
    if (!copy_impl || !move_impl) _exit(118);
    const char *path = getenv("RPC_ALLOCS");
    if (!path) return;
    int fd = open(path,O_RDWR);
    if (fd < 0) _exit(119);
    records = mmap(NULL,sizeof *records,PROT_READ|PROT_WRITE,MAP_SHARED,fd,0);
    if (records == MAP_FAILED) _exit(120);
    close(fd);
}
static void record(size_t n, unsigned move) {
    if (n<64 || !records || !atomic_load_explicit(&records->armed,memory_order_relaxed) || in_hook) return;
    in_hook=1;
    uint64_t i=atomic_fetch_add_explicit(&records->used,1,memory_order_relaxed);
    if (i<SLOTS) {
        struct row *r=&records->rows[i];
        r->size_op=(uint64_t)n | ((uint64_t)move<<63);
        struct cursor c={r,0};
        _Unwind_Backtrace(collect,&c);
    }
    in_hook=0;
}
void *memcpy(void *dest,const void *src,size_t n) {
    record(n,0);
    return copy_impl ? copy_impl(dest,src,n) : bootstrap(dest,src,n);
}
void *memmove(void *dest,const void *src,size_t n) {
    record(n,1);
    return move_impl ? move_impl(dest,src,n) : bootstrap(dest,src,n);
}
